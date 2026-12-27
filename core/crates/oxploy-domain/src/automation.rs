//! Automation pure types (P20): procedures, plain-English schedules, and
//! the versioned resource TOML document model.
//!
//! This module is pure (no I/O): parsing plain-English schedule forms,
//! matching name patterns, redacting secrets from an exported resource,
//! and diffing a desired document against what exists. The database,
//! queue and TOML serialisation live in `oxploy-jobs` and `oxploy-api`.
//!
//! Komodo is GPL-3.0 (D-11): this is designed from its public docs and
//! API names only; no Komodo source was read or copied.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Versioned TOML document model (P20.S04)
// ---------------------------------------------------------------------------

/// The current version of the resource TOML format. A document whose
/// `version` is not this is refused, so a future format change can bump
/// it and migrate explicitly instead of silently misreading a file.
pub const RESOURCE_TOML_VERSION: u32 = 1;

/// One resource in a [`ResourceDocument`]: its type, its natural key
/// (`name`, unique within the type for sync purposes), its database id
/// when known, and its fields as a JSON object.
///
/// Field values are JSON values, which TOML represents directly for the
/// scalar, list and table shapes resources carry. Secret-valued fields
/// never hold a value here: [`redact_resource_fields`] replaces them
/// with a `{"secret_ref": "oxploy-secret://..."}` reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceEntry {
    /// The resource type: `organization`, `project`, `environment`,
    /// `application`, `compose`, a database engine slug, `server`,
    /// `registry`, `destination`, `ssh_key`, `backup`, `schedule`,
    /// `domain`, `custom_role` or `tag`.
    #[serde(rename = "type")]
    pub resource_type: String,
    /// The natural key of the resource within its type: `app_name` for
    /// applications, composes and databases, the slug or name for an
    /// organization, and the name elsewhere.
    pub name: String,
    /// The database id, when the entry came from the panel. A desired
    /// document from Git usually omits it and is matched by
    /// [`ResourceEntry::key`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The resource's fields. Linkage to a parent (project,
    /// environment, organization, server) is by the parent's natural
    /// key in a `*_name`-style field, so a document is portable to an
    /// empty panel.
    #[serde(default)]
    pub fields: BTreeMap<String, serde_json::Value>,
}

impl ResourceEntry {
    /// The sync identity of this entry: `(type, natural key)`.
    #[must_use]
    pub fn key(&self) -> (String, String) {
        (self.resource_type.clone(), self.name.clone())
    }
}

/// A whole panel (or a slice of it) as TOML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceDocument {
    /// [`RESOURCE_TOML_VERSION`].
    pub version: u32,
    /// The resources, in dependency order (parents before children).
    #[serde(default)]
    pub resources: Vec<ResourceEntry>,
}

impl ResourceDocument {
    /// A document of the current version.
    #[must_use]
    pub fn new(resources: Vec<ResourceEntry>) -> Self {
        Self { version: RESOURCE_TOML_VERSION, resources }
    }

    /// Refuse a document of another version.
    pub fn check_version(&self) -> Result<(), String> {
        if self.version == RESOURCE_TOML_VERSION {
            Ok(())
        } else {
            Err(format!(
                "unsupported resource TOML version {} (this panel writes version {RESOURCE_TOML_VERSION})",
                self.version
            ))
        }
    }
}

/// Field names whose values are secrets and must never be exported.
pub const SECRET_FIELDS: &[&str] = &[
    "password",
    "database_password",
    "secret_access_key",
    "access_key",
    "build_secrets",
    "refresh_token",
    "manual_webhook_secret_github",
    "manual_webhook_secret_gitlab",
    "manual_webhook_secret_gitea",
    "manual_webhook_secret_bitbucket",
    "manual_webhook_secret_azure",
    "manual_webhook_secret_soft_serve",
    "cloudflare_tunnel_token",
    "agent_token_hash",
    "private_key",
    "key",
    "token",
];

/// Whether `field` must be redacted in an export.
#[must_use]
pub fn is_secret_field(field: &str) -> bool {
    SECRET_FIELDS.contains(&field)
        || field.ends_with("_password")
        || field.ends_with("_secret")
        || field.ends_with("_token")
        || field == "env"
}

/// The reference an export writes in place of a secret value.
///
/// It names where the value lives (the panel's secret store for that
/// resource and field) without holding it. An import cannot resolve it
/// to a value, so it leaves the field empty and reports it; that is the
/// documented behaviour of the format (P20.S04: "secrets appear only
/// as references, never as values").
#[must_use]
pub fn secret_ref(resource_type: &str, name: &str, field: &str) -> String {
    format!("oxploy-secret://{resource_type}/{name}/{field}")
}

/// Whether `value` is a secret reference written by [`secret_ref`].
#[must_use]
pub fn is_secret_ref(value: &serde_json::Value) -> bool {
    value.as_str().is_some_and(|s| s.starts_with("oxploy-secret://"))
}

/// Replace every secret value in `fields` with its reference, in place.
///
/// `env` (the legacy `KEY=value` text of an application or database) is
/// handled line by line: a variable whose key looks secret
/// (PASSWORD, SECRET, TOKEN or KEY in the name) loses its value, the
/// rest keep theirs, so the exported file stays useful configuration
/// without leaking a credential.
pub fn redact_resource_fields(
    resource_type: &str,
    name: &str,
    fields: &mut BTreeMap<String, serde_json::Value>,
) {
    for (field, value) in fields.iter_mut() {
        if field == "env" {
            if let Some(text) = value.as_str() {
                *value = serde_json::Value::String(redact_env_text(text));
            } else {
                *value = serde_json::Value::String(secret_ref(resource_type, name, field));
            }
        } else if is_secret_field(field) && !value.is_null() {
            *value = serde_json::Value::String(secret_ref(resource_type, name, field));
        }
    }
}

/// Redact the values of secret-looking variables in `KEY=value` env text.
#[must_use]
pub fn redact_env_text(text: &str) -> String {
    text.lines()
        .map(|line| {
            let Some((key, _value)) = line.split_once('=') else {
                return line.to_owned();
            };
            let upper = key.trim().to_ascii_uppercase();
            if upper.contains("PASSWORD")
                || upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.ends_with("_KEY")
                || upper == "KEY"
            {
                format!("{key}=")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Sync diff (P20.S05)
// ---------------------------------------------------------------------------

/// One resource that exists in the panel but not in the desired
/// document (or whose fields differ are listed under [`SyncDiff::updates`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExistingRef {
    /// The resource type.
    #[serde(rename = "type")]
    pub resource_type: String,
    /// Its natural key.
    pub name: String,
    /// Its database id.
    pub id: Option<String>,
}

/// A desired entry that changes an existing resource, with the fields
/// that differ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncUpdate {
    /// The desired form.
    pub entry: ResourceEntry,
    /// The existing database id it updates.
    pub id: Option<String>,
    /// Names of the fields that differ (or are only on one side).
    pub changed_fields: Vec<String>,
}

/// The difference between a desired document and the panel, as the
/// sync preview shows it (AUT-006).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncDiff {
    /// Resources to create, in dependency order.
    #[serde(default)]
    pub creates: Vec<ResourceEntry>,
    /// Resources to update, in dependency order.
    #[serde(default)]
    pub updates: Vec<SyncUpdate>,
    /// Resources to delete (reverse dependency order). Empty unless
    /// deletes are enabled: the sync engine never proposes a delete
    /// while they are off, and a resource missing from the file simply
    /// survives (P20.S05 acceptance).
    #[serde(default)]
    pub deletes: Vec<ExistingRef>,
    /// How many desired resources already match the panel.
    #[serde(default)]
    pub unchanged: usize,
}

impl SyncDiff {
    /// Whether applying this diff would change anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.creates.is_empty() && self.updates.is_empty() && self.deletes.is_empty()
    }
}

/// Compute the diff between `desired` and `existing` (AUT-005/006).
///
/// Matching is by [`ResourceEntry::key`]. A desired entry with no match
/// is a create; a match whose fields differ (secret references are
/// compared as the reference text, so an exported-then-imported secret
/// field never reads as a change loop) is an update listing the changed
/// fields; an existing entry with no desired match is a delete, but
/// only when `delete_enabled` holds.
#[must_use]
pub fn compute_diff(
    desired: &[ResourceEntry],
    existing: &[ResourceEntry],
    delete_enabled: bool,
) -> SyncDiff {
    let mut diff = SyncDiff::default();
    let existing_by_key: BTreeMap<(String, String), &ResourceEntry> =
        existing.iter().map(|e| (e.key(), e)).collect();
    let desired_keys: std::collections::BTreeSet<(String, String)> =
        desired.iter().map(ResourceEntry::key).collect();

    for entry in desired {
        match existing_by_key.get(&entry.key()) {
            None => diff.creates.push(entry.clone()),
            Some(current) => {
                let changed = changed_fields(&entry.fields, &current.fields);
                if changed.is_empty() {
                    diff.unchanged += 1;
                } else {
                    diff.updates.push(SyncUpdate {
                        entry: entry.clone(),
                        id: current.id.clone(),
                        changed_fields: changed,
                    });
                }
            }
        }
    }

    if delete_enabled {
        for current in existing {
            if !desired_keys.contains(&current.key()) {
                diff.deletes.push(ExistingRef {
                    resource_type: current.resource_type.clone(),
                    name: current.name.clone(),
                    id: current.id.clone(),
                });
            }
        }
        diff.deletes.reverse();
    }
    diff
}

/// The managed fields (those `desired` carries) on which it and
/// `current` disagree, treating a
/// secret reference as equal to any stored secret (see
/// [`compute_diff`]).
#[must_use]
pub fn changed_fields(
    desired: &BTreeMap<String, serde_json::Value>,
    current: &BTreeMap<String, serde_json::Value>,
) -> Vec<String> {
    // Only the fields the desired document carries are managed: a
    // field it does not mention keeps whatever the panel holds, so
    // applying a partial document makes the next diff empty instead
    // of proposing the same update forever.
    let mut keys: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    keys.extend(desired.keys().map(String::as_str));
    keys.into_iter()
        .filter(|field| {
            let d = desired.get(*field);
            let c = current.get(*field);
            if d == c {
                return false;
            }
            if *field == "env" {
                return !env_matches(d, c);
            }
            // A secret reference on the desired side names whatever
            // secret the panel stores; it is not a change.
            !(d.is_some_and(is_secret_ref) && is_secret_field(field))
        })
        .map(ToOwned::to_owned)
        .collect()
}

fn env_matches(desired: Option<&serde_json::Value>, current: Option<&serde_json::Value>) -> bool {
    match (desired.and_then(serde_json::Value::as_str), current.and_then(serde_json::Value::as_str))
    {
        (Some(d), Some(c)) => redact_env_text(d) == redact_env_text(c),
        _ => desired == current,
    }
}

/// Dependency order for creating resources: parents first. The order
/// is by resource type rank; entries of the same type keep their
/// document order.
#[must_use]
pub fn dependency_rank(resource_type: &str) -> usize {
    match resource_type {
        "organization" => 0,
        "project" => 1,
        "environment" => 2,
        "server" | "registry" | "destination" | "ssh_key" | "custom_role" | "tag" => 3,
        "application" | "compose" | "postgres" | "mysql" | "mariadb" | "mongo" | "redis"
        | "libsql" | "keydb" | "dragonfly" | "clickhouse" | "sqlite" | "valkey" | "postgis"
        | "timescaledb" | "rustfs" | "cassandra" | "scylla" => 4,
        "domain" | "backup" | "schedule" => 5,
        _ => 6,
    }
}

/// Sort `entries` into dependency order (stable).
pub fn sort_dependency_order(entries: &mut [ResourceEntry]) {
    entries.sort_by_key(|e| dependency_rank(&e.resource_type));
}

// ---------------------------------------------------------------------------
// Procedures (P20.S01)
// ---------------------------------------------------------------------------

/// The step kinds a procedure stage may carry. Anything else is refused
/// on write with a 422 listing these.
pub const PROCEDURE_STEP_KINDS: &[&str] = &[
    "deploy_application",
    "deploy_compose",
    "deploy_database",
    "run_action",
    "run_repo",
    "command",
];

/// One action inside one stage of a procedure. Actions in a stage run
/// in parallel; stages run in order (AUT-001).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProcedureStep {
    /// One of [`PROCEDURE_STEP_KINDS`].
    pub kind: String,
    /// What the run log calls this step; defaults to the kind and target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The application to deploy (`deploy_application`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_id: Option<String>,
    /// The compose to deploy (`deploy_compose`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose_id: Option<String>,
    /// The database engine slug (`deploy_database`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_type: Option<String>,
    /// The database id (`deploy_database`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_id: Option<String>,
    /// A name pattern instead of an id (AUT-002): every matching
    /// application (or compose, for `deploy_compose`) is deployed.
    /// Matched against the resource name and its `app_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_pattern: Option<String>,
    /// The scripted action to run (`run_action`, AUT-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    /// The repo resource to clone/pull and script (`run_repo`, AUT-009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    /// A shell command to run on the step's server (`command`), through
    /// `ServerContext`. The procedure author writes it on purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The server the step runs on; `None` means the target resource's
    /// server, or the local server for a `command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
}

impl ProcedureStep {
    /// Validate one step, naming the offending field for a 422.
    pub fn validate(&self) -> Result<(), String> {
        if !PROCEDURE_STEP_KINDS.contains(&self.kind.as_str()) {
            return Err(format!(
                "unknown step kind '{}' (expected one of {})",
                self.kind,
                PROCEDURE_STEP_KINDS.join(", ")
            ));
        }
        let need = |present: bool, what: &str| {
            if present { Ok(()) } else { Err(format!("a {} step needs {what}", self.kind)) }
        };
        match self.kind.as_str() {
            "deploy_application" => need(
                self.application_id.as_deref().is_some_and(|s| !s.trim().is_empty())
                    || self.name_pattern.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "application_id or name_pattern",
            ),
            "deploy_compose" => need(
                self.compose_id.as_deref().is_some_and(|s| !s.trim().is_empty())
                    || self.name_pattern.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "compose_id or name_pattern",
            ),
            "deploy_database" => need(
                self.database_type.as_deref().is_some_and(|s| !s.trim().is_empty())
                    && self.database_id.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "database_type and database_id",
            ),
            "run_action" => {
                need(self.action_id.as_deref().is_some_and(|s| !s.trim().is_empty()), "action_id")
            }
            "run_repo" => {
                need(self.repo_id.as_deref().is_some_and(|s| !s.trim().is_empty()), "repo_id")
            }
            "command" => {
                need(self.command.as_deref().is_some_and(|s| !s.trim().is_empty()), "command")
            }
            _ => Ok(()),
        }
    }

    /// What the run log calls this step.
    #[must_use]
    pub fn label_or(&self, fallback: &str) -> String {
        self.label.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| fallback.to_owned())
    }
}

/// Validate a whole procedure body: at least one stage, no empty stage,
/// every step valid.
pub fn validate_stages(stages: &[Vec<ProcedureStep>]) -> Result<(), String> {
    if stages.is_empty() {
        return Err("a procedure needs at least one stage".to_owned());
    }
    for (index, stage) in stages.iter().enumerate() {
        if stage.is_empty() {
            return Err(format!("stage {} is empty", index + 1));
        }
        for step in stage {
            step.validate().map_err(|e| format!("stage {}: {e}", index + 1))?;
        }
    }
    Ok(())
}

/// Whether `name` matches a batch `pattern` (AUT-002).
///
/// A pattern with `*` is a full-name glob (`*` any run, `?` one
/// character), matched case-insensitively. Without a wildcard it is a
/// case-insensitive substring, so `api` finds `my-api` and `API-v2`.
#[must_use]
pub fn name_pattern_matches(pattern: &str, name: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let (pattern, name) = (pattern.to_ascii_lowercase(), name.to_ascii_lowercase());
    if !pattern.contains(['*', '?']) {
        return name.contains(&pattern);
    }
    glob_matches(&pattern, &name)
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark): (Option<usize>, usize) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(star_at) = star {
            pi = star_at + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ---------------------------------------------------------------------------
// Plain-English schedules (P20.S03)
// ---------------------------------------------------------------------------

/// A schedule expression after parsing: the cron it fires on and a
/// canonical plain-English rendering of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSchedule {
    /// The normalised 5-field cron expression.
    pub cron: String,
    /// The canonical English form shown next to the user's input.
    pub english: String,
}

const WEEKDAYS: &[(&str, u32)] = &[
    ("sunday", 0),
    ("monday", 1),
    ("tuesday", 2),
    ("wednesday", 3),
    ("thursday", 4),
    ("friday", 5),
    ("saturday", 6),
];

/// Parse a cron expression or one of the supported plain-English forms
/// into a 5-field cron expression.
///
/// Supported English forms (case-insensitive): `every minute`,
/// `every N minutes`, `every hour`, `every N hours`,
/// `every day at HH:MM`, `every weekday at HH:MM`,
/// `every weekend at HH:MM`, `every <weekday> at HH:MM` and
/// `every month on day D at HH:MM`, with `daily at HH:MM` as an alias
/// of the day form. Anything else is an error the API answers 422.
pub fn parse_schedule_expression(input: &str) -> Result<ParsedSchedule, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("the schedule expression is blank".to_owned());
    }
    if let Some(parsed) = parse_english(trimmed) {
        return parsed;
    }
    parse_cron(trimmed).map(|cron| ParsedSchedule { english: cron.clone(), cron })
}

fn parse_english(input: &str) -> Option<Result<ParsedSchedule, String>> {
    let lower = input.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let ok = |cron: String, english: String| Some(Ok(ParsedSchedule { cron, english }));

    if words.first() == Some(&"every") && words.len() >= 2 {
        match words[1] {
            "minute" if words.len() == 2 => {
                return ok("* * * * *".into(), "every minute".into());
            }
            "hour" if words.len() == 2 => {
                return ok("0 * * * *".into(), "every hour".into());
            }
            _ => {}
        }
        if words.len() == 3 && (words[2] == "minutes" || words[2] == "hours") {
            if let Ok(n) = words[1].parse::<u32>() {
                if words[2] == "minutes" && (1..60).contains(&n) {
                    let cron =
                        if n == 1 { "* * * * *".to_owned() } else { format!("*/{n} * * * *") };
                    return ok(cron, format!("every {n} minutes"));
                }
                if words[2] == "hours" && (1..24).contains(&n) {
                    let cron =
                        if n == 1 { "0 * * * *".to_owned() } else { format!("0 */{n} * * *") };
                    return ok(cron, format!("every {n} hours"));
                }
                return Some(Err(format!(
                    "'every {} {}' is out of range (1-59 minutes, 1-23 hours)",
                    words[1], words[2]
                )));
            }
            return Some(Err(format!("cannot read '{input}' as a schedule")));
        }
    }

    let at_time = |words: &[&str]| -> Option<(u32, u32)> {
        let pos = words.iter().position(|w| *w == "at")?;
        let time = words.get(pos + 1)?;
        parse_clock(time).ok()
    };
    if let Some((hour, minute)) = at_time(&words) {
        let clock = format!("{hour:02}:{minute:02}");
        let base = |dom: &str, dow: &str| format!("{minute} {hour} {dom} * {dow}");
        if words.first() == Some(&"daily") {
            return ok(base("*", "*"), format!("every day at {clock}"));
        }
        if words.len() >= 2 && words[0] == "every" {
            match words[1] {
                "day" => return ok(base("*", "*"), format!("every day at {clock}")),
                "weekday" => return ok(base("*", "1-5"), format!("every weekday at {clock}")),
                "weekend" => return ok(base("*", "0,6"), format!("every weekend at {clock}")),
                "month" => {
                    if words.get(2) == Some(&"on")
                        && words.get(3) == Some(&"day")
                        && let Ok(day) = words.get(4).copied().unwrap_or("").parse::<u32>()
                    {
                        if (1..=28).contains(&day) {
                            return ok(
                                base(&day.to_string(), "*"),
                                format!("every month on day {day} at {clock}"),
                            );
                        }
                        return Some(Err(format!(
                            "'{input}': the day of the month must be between 1 and 28"
                        )));
                    }
                    return Some(Err(format!(
                        "'{input}' is not a supported schedule; try 'every month on day 1 at 02:00'"
                    )));
                }
                other => {
                    if let Some((_, dow)) = WEEKDAYS.iter().find(|(name, _)| *name == other) {
                        let day_name =
                            WEEKDAYS.iter().find(|(_, d)| d == dow).map_or("", |(n, _)| n);
                        return ok(
                            base("*", &dow.to_string()),
                            format!("every {day_name} at {clock}"),
                        );
                    }
                }
            }
        }
        return Some(Err(format!(
            "'{input}' is not a supported schedule; try 'every day at 03:00' or a cron expression"
        )));
    }

    None
}

fn parse_clock(time: &str) -> Result<(u32, u32), String> {
    let (digits, meridiem) = time.strip_suffix("pm").map_or_else(
        || time.strip_suffix("am").map_or((time, None), |rest| (rest, Some(false))),
        |rest| (rest, Some(true)),
    );
    let (h, m) = digits
        .split_once(':')
        .ok_or_else(|| format!("'{time}' is not a time of day (expected HH:MM)"))?;
    let hour: u32 = h.parse().map_err(|_| format!("'{time}' is not a time of day"))?;
    let minute: u32 = m.parse().map_err(|_| format!("'{time}' is not a time of day"))?;
    if minute > 59 {
        return Err(format!("'{time}': the minutes must be between 0 and 59"));
    }
    let hour = match meridiem {
        Some(true) if hour == 12 => 12,
        Some(true) if (1..12).contains(&hour) => hour + 12,
        Some(false) if hour == 12 => 0,
        Some(_) if hour > 12 => return Err(format!("'{time}': the hour must be 1-12 with am/pm")),
        _ => hour,
    };
    if hour > 23 {
        return Err(format!("'{time}': the hour must be between 0 and 23"));
    }
    Ok((hour, minute))
}

fn parse_cron(input: &str) -> Result<String, String> {
    let fields: Vec<&str> = input.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(format!(
            "'{input}' is neither a cron expression (5 fields: minute hour day-of-month month day-of-week) nor a supported English form such as 'every day at 03:00'"
        ));
    }
    let ranges = [(0u32, 59u32), (0, 23), (1, 31), (1, 12), (0, 7)];
    for (index, field) in fields.iter().enumerate() {
        validate_cron_field(field, ranges[index])
            .map_err(|e| format!("'{input}': field {} ('{field}'): {e}", index + 1))?;
    }
    Ok(fields.join(" "))
}

fn validate_cron_field(field: &str, (lo, hi): (u32, u32)) -> Result<(), String> {
    for part in field.split(',') {
        if part.is_empty() {
            return Err("empty list item".to_owned());
        }
        let base = match part.split_once('/') {
            Some((base, step)) => {
                let step: u32 = step.parse().map_err(|_| "the step is not a number".to_owned())?;
                if step == 0 {
                    return Err("the step must not be 0".to_owned());
                }
                base
            }
            None => part,
        };
        if base == "*" {
            continue;
        }
        let (from, to) = match base.split_once('-') {
            Some((a, b)) => (a, Some(b)),
            None => (base, None),
        };
        let from: u32 = from.parse().map_err(|_| format!("'{from}' is not a number"))?;
        if !(lo..=hi).contains(&from) {
            return Err(format!("{from} is outside {lo}-{hi}"));
        }
        if let Some(to) = to {
            let to: u32 = to.parse().map_err(|_| format!("'{to}' is not a number"))?;
            if !(lo..=hi).contains(&to) || to < from {
                return Err(format!("'{base}' is not a valid range within {lo}-{hi}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn schedule_english_forms_parse_to_cron() {
        let cases: &[(&str, &str)] = &[
            ("Every day at 03:00", "0 3 * * *"),
            ("every weekday at 09:30", "30 9 * * 1-5"),
            ("every weekend at 10:00", "0 10 * * 0,6"),
            ("Every Monday at 08:00", "0 8 * * 1"),
            ("every month on day 1 at 02:00", "0 2 1 * *"),
            ("every 15 minutes", "*/15 * * * *"),
            ("every hour", "0 * * * *"),
            ("every minute", "* * * * *"),
            ("daily at 23:59", "59 23 * * *"),
            ("every 2 hours", "0 */2 * * *"),
            ("0 2 * * *", "0 2 * * *"),
        ];
        for (input, cron) in cases {
            let parsed = parse_schedule_expression(input)
                .unwrap_or_else(|e| panic!("{input} should parse: {e}"));
            assert_eq!(parsed.cron, *cron, "input {input}");
        }
    }

    #[test]
    fn schedule_english_rejects_bad_input() {
        for input in [
            "",
            "  ",
            "not a schedule",
            "every day at 25:00",
            "61 * * * *",
            "* * * *",
            "every 90 minutes",
            "every month on day 31 at 02:00",
            "0 2 * * 9",
        ] {
            assert!(parse_schedule_expression(input).is_err(), "input {input:?} must be refused");
        }
    }

    #[test]
    fn name_patterns_match_glob_and_substring() {
        assert!(name_pattern_matches("api-*", "api-server"));
        assert!(name_pattern_matches("api", "my-api"));
        assert!(name_pattern_matches("*prod*", "app-prod-1"));
        assert!(!name_pattern_matches("api-*", "worker"));
        assert!(!name_pattern_matches("", "anything"));
    }

    #[test]
    fn secrets_are_redacted_in_exports() {
        let mut fields: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        fields.insert("database_password".into(), serde_json::json!("hunter2"));
        fields.insert("name".into(), serde_json::json!("payments"));
        fields.insert(
            "env".into(),
            serde_json::json!("PUBLIC=1\nDB_PASSWORD=hunter2\nTOKEN_XYZ=abc\nPLAIN=ok"),
        );
        redact_resource_fields("postgres", "payments", &mut fields);
        assert_eq!(
            fields["database_password"],
            serde_json::json!("oxploy-secret://postgres/payments/database_password")
        );
        assert_eq!(fields["name"], serde_json::json!("payments"));
        let env = fields["env"].as_str().expect("env text");
        assert!(env.contains("PUBLIC=1"), "{env}");
        assert!(env.contains("PLAIN=ok"), "{env}");
        assert!(!env.contains("hunter2"), "{env}");
        assert!(!env.contains("abc"), "{env}");
    }

    #[test]
    fn sync_diff_lists_creates_updates_and_honours_delete_flag() {
        let mk =
            |resource_type: &str, name: &str, fields: &[(&str, serde_json::Value)]| ResourceEntry {
                resource_type: resource_type.into(),
                name: name.into(),
                id: Some(format!("{name}-id")),
                fields: fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
            };
        let existing = vec![
            mk(
                "application",
                "api",
                &[("name", serde_json::json!("API")), ("replicas", serde_json::json!(1))],
            ),
            mk("application", "old", &[("name", serde_json::json!("Old"))]),
        ];
        let desired = vec![
            mk(
                "application",
                "api",
                &[("name", serde_json::json!("API")), ("replicas", serde_json::json!(3))],
            ),
            mk("application", "web", &[("name", serde_json::json!("Web"))]),
        ];
        let diff = compute_diff(&desired, &existing, false);
        assert_eq!(diff.creates.len(), 1);
        assert_eq!(diff.creates[0].name, "web");
        assert_eq!(diff.updates.len(), 1);
        assert_eq!(diff.updates[0].changed_fields, vec!["replicas"]);
        assert!(diff.deletes.is_empty(), "deletes off: nothing is proposed");

        let diff = compute_diff(&desired, &existing, true);
        assert_eq!(diff.deletes.len(), 1);
        assert_eq!(diff.deletes[0].name, "old");

        let after = vec![
            mk(
                "application",
                "api",
                &[("name", serde_json::json!("API")), ("replicas", serde_json::json!(3))],
            ),
            mk("application", "web", &[("name", serde_json::json!("Web"))]),
            mk("application", "old", &[("name", serde_json::json!("Old"))]),
        ];
        let second = compute_diff(&desired, &after, false);
        assert!(second.is_empty(), "{second:?}");
    }
}
