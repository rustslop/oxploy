//! Edge security API (P25, EDG-001–EDG-006, EDG-009).
//!
//! Authenticated: rule CRUD with write-time validation (`422` on a bad
//! rule), a dry-run evaluator, per-project settings (fail-open choice,
//! attack mode, signature mode, GeoIP file, asset cache), the signature
//! catalogue, recorded hits and cache purge.
//!
//! Public (the proxies' forward-auth hook, O-8): `/edge/forward-auth`
//! decides every request to a protected host — signatures, rules, the
//! access gate, attack mode, in that order — and answers `200` (the
//! request passes, with the decision headers the proxies copy onto it),
//! a block/redirect answer, or a `401` carrying the challenge page or a
//! pointer at the entry. The entry endpoints (`/edge/entry`,
//! `/edge/gate-return`, `/edge/gate-handoff`, `/edge/challenge*`) run on
//! the application's own origin through the `/.oxploy/` proxy route, so
//! their cookies stick to the app host. When the rule service cannot
//! decide, the project's fail-open setting chooses.
//!
//! The decision order and answers live in [`decide_edge`], pure over the
//! loaded configuration, so the dry-run and live paths cannot drift.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::SystemTime;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use oxploy_domain::access_gate::{GateDecision, GateMode, GateUser, decide_gate};
use oxploy_domain::edge::{
    ActionKind, Decision, GeoTable, Mode, RequestView, RuleDefinition, assign_ids, describe_rule,
    evaluate_rules, parse_cookies, validate_rule,
};
use oxploy_domain::permissions::{Action as PermAction, ResourceType};
use oxploy_domain::shield;
use oxploy_domain::signatures::find_signatures;
use oxploy_infra::db::entities::{
    access_gate, application, domain, edge_hit, edge_rule, edge_settings, environment, user_group,
    user_group_member,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, Statement,
};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::{AuthUser, ClientIp, session_checks_pass};
use crate::routers::{access_gate as gate_router, proxy_sync};
use crate::state::AppState;

/// The gate cookie set on the application host after handoff (P25.S03).
pub const GATE_COOKIE: &str = "oxploy_edge_gate";
/// The path prefix the proxies route to the panel on the application's
/// own host (the Traefik entry router, the Caddy entry handle).
const ENTRY_PREFIX: &str = "/.oxploy";
/// Seconds a gate cookie stays valid after handoff (7 days).
const GATE_COOKIE_TTL_SECS: u64 = 7 * 86_400;
/// Seconds a gate handoff token stays valid (2 minutes: it rides one
/// redirect).
const HANDOFF_TTL_SECS: u64 = 120;

// ---------------------------------------------------------------------------
// Loaded configuration and the pure decision
// ---------------------------------------------------------------------------

/// The settings of a project as the hook reads them (defaults when the
/// project has no settings row yet).
#[derive(Debug, Clone)]
pub struct SettingsView {
    /// The fail open.
    pub fail_open: bool,
    /// The attack mode enabled.
    pub attack_mode_enabled: bool,
    /// The attack difficulty.
    pub attack_difficulty: i32,
    /// The signature mode.
    pub signature_mode: String,
    /// The geoip path.
    pub geoip_path: Option<String>,
    /// The cache enabled.
    pub cache_enabled: bool,
    /// The cache ttl secs.
    pub cache_ttl_secs: i32,
    /// The cache version.
    pub cache_version: i64,
    /// Controllable test/ops fault injection (P25.S01, EDG-001).
    pub fault_inject: Option<String>,
}

impl Default for SettingsView {
    fn default() -> Self {
        Self {
            fail_open: true,
            attack_mode_enabled: false,
            attack_difficulty: i32::from(shield::DEFAULT_DIFFICULTY),
            signature_mode: "off".to_owned(),
            geoip_path: None,
            cache_enabled: false,
            cache_ttl_secs: 3600,
            cache_version: 0,
            fault_inject: None,
        }
    }
}

fn settings_view(row: Option<&edge_settings::Model>) -> SettingsView {
    row.map_or_else(SettingsView::default, |row| SettingsView {
        fail_open: row.fail_open,
        attack_mode_enabled: row.attack_mode_enabled,
        attack_difficulty: row.attack_difficulty,
        signature_mode: row.signature_mode.clone(),
        geoip_path: row.geoip_path.clone(),
        cache_enabled: row.cache_enabled,
        cache_ttl_secs: row.cache_ttl_secs,
        cache_version: row.cache_version,
        fault_inject: row.fault_inject.clone(),
    })
}

/// The access gate of an application as the hook reads it.
#[derive(Debug, Clone)]
pub struct GateView {
    /// The mode.
    pub mode: GateMode,
    /// The provider id.
    pub provider_id: Option<String>,
    /// The team domain.
    pub team_domain: Option<String>,
    /// The audience.
    pub audience: Option<String>,
    /// The allow emails.
    pub allow_emails: Vec<String>,
    /// The allow groups.
    pub allow_groups: Vec<String>,
}

fn gate_view(row: &access_gate::Model) -> GateView {
    GateView {
        mode: GateMode::parse(&row.mode).unwrap_or(GateMode::Panel),
        provider_id: row.provider_id.clone(),
        team_domain: row.team_domain.clone(),
        audience: row.audience.clone(),
        allow_emails: string_list(&row.allow_emails),
        allow_groups: string_list(&row.allow_groups),
    }
}

fn string_list(value: &serde_json::Value) -> Vec<String> {
    value.as_array().map_or_default(|items| {
        items.iter().filter_map(|item| item.as_str().map(ToOwned::to_owned)).collect()
    })
}

/// Everything the hook needs for one host, loaded from the rows.
#[derive(Debug, Clone)]
pub struct LoadedEdge {
    /// The project id.
    pub project_id: String,
    /// The environment id.
    pub environment_id: String,
    /// The application id.
    pub application_id: Option<String>,
    /// The settings.
    pub settings: SettingsView,
    /// The rules.
    pub rules: Vec<RuleDefinition>,
    /// The gate.
    pub gate: Option<GateView>,
}

/// A match worth recording in `edge_hit`.
#[derive(Debug, Clone)]
pub struct HitRecord {
    /// The kind.
    pub kind: String,
    /// The name.
    pub name: String,
    /// The decision.
    pub decision: String,
}

/// The gate's answer for this request, worked out by the caller (it
/// needs the session row or the Cloudflare JWKS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateOutcome {
    /// Signed in and allowed (or no gate).
    Allow,
    /// No usable sign-in: send the visitor to the entry.
    Login,
    /// Signed in but not on the allow-list.
    Deny,
    /// A credential was presented and refused (forged Cloudflare JWT).
    Forged,
}

/// The challenge page, built by the caller (it needs the shield key and
/// the visitor identity).
#[derive(Debug, Clone)]
pub struct ChallengePage {
    /// The html.
    pub html: String,
}

/// What the hook answers.
#[derive(Debug, Clone)]
pub struct EdgeOutcome {
    /// The status.
    pub status: u16,
    /// The headers.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: String,
    /// The decision.
    pub decision: String,
    /// The hits.
    pub hits: Vec<HitRecord>,
}

fn is_static_asset(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".css", ".js", ".mjs", ".map", ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".avif",
        ".ico", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".pdf", ".wasm",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn block_outcome(status: u16, body: String, decision: &str, hits: Vec<HitRecord>) -> EdgeOutcome {
    EdgeOutcome {
        status,
        headers: vec![("X-Oxploy-Edge-Decision".to_owned(), decision.to_owned())],
        body,
        decision: decision.to_owned(),
        hits,
    }
}

/// The pure decision: signatures, rules, gate, then attack mode.
///
/// `clearance` says the visitor holds a live shield clearance for this
/// project; `gate_entry_url` is where an anonymous visitor is sent to
/// sign in; `challenge` is the page to serve when a challenge is needed.
pub fn decide_edge(
    loaded: &LoadedEdge,
    req: &RequestView,
    clearance: bool,
    gate: GateOutcome,
    gate_entry_url: &str,
    challenge: Option<&ChallengePage>,
) -> EdgeOutcome {
    let mut hits: Vec<HitRecord> = Vec::new();
    // 1. Known exploit signatures.
    if loaded.settings.signature_mode != "off" {
        let agent = req.headers.get("user-agent").cloned().unwrap_or_default();
        let found = find_signatures(&req.path, &req.raw_query, &agent);
        for sig in &found {
            hits.push(HitRecord {
                kind: "signature".to_owned(),
                name: sig.name.to_owned(),
                decision: if loaded.settings.signature_mode == "block" {
                    "blocked".to_owned()
                } else {
                    "logged".to_owned()
                },
            });
        }
        if loaded.settings.signature_mode == "block" && !found.is_empty() {
            return block_outcome(
                403,
                "Blocked: known exploit signature.".to_owned(),
                "signature_block",
                hits,
            );
        }
    }
    // 2. Edge rules (the same evaluation the dry run performs).
    let evaluation = evaluate_rules(&loaded.rules, req);
    for rule_id in &evaluation.logged_rule_ids {
        hits.push(HitRecord {
            kind: "rule_log".to_owned(),
            name: rule_id.clone(),
            decision: "logged".to_owned(),
        });
    }
    match &evaluation.decision {
        Decision::Block { status, body } => {
            return block_outcome(*status, body.clone(), "block", hits);
        }
        Decision::Redirect { target, status } => {
            return EdgeOutcome {
                status: *status,
                headers: vec![
                    ("X-Oxploy-Edge-Decision".to_owned(), "redirect".to_owned()),
                    ("Location".to_owned(), target.clone()),
                ],
                body: String::new(),
                decision: "redirect".to_owned(),
                hits,
            };
        }
        Decision::Rewrite { target_path, headers: rewrite_headers } => {
            let mut headers = vec![("X-Oxploy-Edge-Decision".to_owned(), "rewrite".to_owned())];
            if let Some(path) = target_path {
                headers.push(("X-Oxploy-Rewrite-Path".to_owned(), path.clone()));
            }
            if !rewrite_headers.is_empty() {
                let encoded = serde_json::to_string(rewrite_headers).unwrap_or_default();
                headers.push(("X-Oxploy-Rewrite-Headers".to_owned(), encoded));
            }
            return EdgeOutcome {
                status: 200,
                headers,
                body: String::new(),
                decision: "rewrite".to_owned(),
                hits,
            };
        }
        Decision::Challenge if !clearance => {
            if let Some(page) = challenge {
                hits.push(HitRecord {
                    kind: "challenge".to_owned(),
                    name: evaluation.matched_rule_id.clone().unwrap_or_default(),
                    decision: "issued".to_owned(),
                });
                return EdgeOutcome {
                    status: 401,
                    headers: vec![
                        ("X-Oxploy-Edge-Decision".to_owned(), "challenge".to_owned()),
                        ("Content-Type".to_owned(), "text/html; charset=utf-8".to_owned()),
                        // The entry, not the body, is what a browser can
                        // rely on: a proxy may discard a forward-auth
                        // error body but keeps the Location.
                        ("Location".to_owned(), gate_entry_url.to_owned()),
                    ],
                    body: page.html.clone(),
                    decision: "challenge".to_owned(),
                    hits,
                };
            }
        }
        Decision::Allow | Decision::Challenge => {}
    }
    // 3. The access gate.
    if loaded.gate.is_some() {
        match gate {
            GateOutcome::Allow => {}
            GateOutcome::Login => {
                hits.push(HitRecord {
                    kind: "gate_deny".to_owned(),
                    name: "login".to_owned(),
                    decision: "login".to_owned(),
                });
                return EdgeOutcome {
                    status: 401,
                    headers: vec![
                        ("X-Oxploy-Edge-Decision".to_owned(), "gate_login".to_owned()),
                        ("Location".to_owned(), gate_entry_url.to_owned()),
                        ("Content-Type".to_owned(), "text/html; charset=utf-8".to_owned()),
                    ],
                    body: format!(
                        "<!doctype html><title>Sign in</title><p><a href=\"{}\">Sign in to continue</a>.</p>",
                        html_escape(gate_entry_url)
                    ),
                    decision: "gate_login".to_owned(),
                    hits,
                };
            }
            GateOutcome::Deny | GateOutcome::Forged => {
                hits.push(HitRecord {
                    kind: "gate_deny".to_owned(),
                    name: if gate == GateOutcome::Forged { "forged_token" } else { "not_allowed" }
                        .to_owned(),
                    decision: "denied".to_owned(),
                });
                return block_outcome(
                    403,
                    "Forbidden by the access gate.".to_owned(),
                    "gate_deny",
                    hits,
                );
            }
        }
    }
    // 4. Attack mode.
    if loaded.settings.attack_mode_enabled
        && !clearance
        && let Some(page) = challenge
    {
        hits.push(HitRecord {
            kind: "challenge".to_owned(),
            name: "attack_mode".to_owned(),
            decision: "issued".to_owned(),
        });
        return EdgeOutcome {
            status: 401,
            headers: vec![
                ("X-Oxploy-Edge-Decision".to_owned(), "challenge".to_owned()),
                ("Content-Type".to_owned(), "text/html; charset=utf-8".to_owned()),
                ("Location".to_owned(), gate_entry_url.to_owned()),
            ],
            body: page.html.clone(),
            decision: "challenge".to_owned(),
            hits,
        };
    }
    let mut headers = vec![("X-Oxploy-Edge-Decision".to_owned(), "allow".to_owned())];
    if loaded.settings.cache_enabled && is_static_asset(&req.path) {
        headers
            .push(("X-Oxploy-Cache-Version".to_owned(), loaded.settings.cache_version.to_string()));
        headers.push((
            "X-Oxploy-Cache-Control".to_owned(),
            format!("public, max-age={}", loaded.settings.cache_ttl_secs.max(0)),
        ));
    }
    EdgeOutcome { status: 200, headers, body: String::new(), decision: "allow".to_owned(), hits }
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn shield_key(state: &AppState) -> Vec<u8> {
    if let Some(key) = &state.encryption_key {
        return (**key).clone();
    }
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"oxploy-edge-shield:");
    hasher.update(state.config.secret.as_bytes());
    hasher.finalize().to_vec()
}

fn host_only(host: &str) -> String {
    let host = host.trim();
    // Strip a port (one colon, digits after it); leave IPv6 literals alone.
    if let Some((name, port)) = host.rsplit_once(':')
        && !name.contains(':')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        return name.to_ascii_lowercase();
    }
    host.to_ascii_lowercase()
}

/// A host resolved to its project (and app, when it has one).
#[derive(Debug, Clone)]
pub struct ResolvedHost {
    /// The domain host.
    pub domain_host: String,
    /// The application id.
    pub application_id: Option<String>,
    /// The project id.
    pub project_id: String,
    /// The environment id.
    pub environment_id: String,
}

/// Resolve a host header to its domain row's project. Exact host first,
/// then a wildcard domain (`*.example.com`) whose suffix matches.
pub async fn resolve_host(db: &sea_orm::DatabaseConnection, host: &str) -> Option<ResolvedHost> {
    let host = host_only(host);
    if host.is_empty() {
        return None;
    }
    let exact = domain::Entity::find()
        .filter(domain::Column::Host.eq(host.clone()))
        .filter(domain::Column::Enabled.eq(true))
        .all(db)
        .await
        .ok()?;
    let mut candidates = exact;
    if candidates.is_empty() {
        let wildcards = domain::Entity::find()
            .filter(domain::Column::Host.starts_with("*."))
            .filter(domain::Column::Enabled.eq(true))
            .all(db)
            .await
            .ok()?;
        candidates = wildcards
            .into_iter()
            .filter(|d| {
                d.host
                    .strip_prefix("*.")
                    .is_some_and(|suffix| host.ends_with(&format!(".{suffix}")) && host != suffix)
            })
            .collect();
    }
    let row = candidates.into_iter().next()?;
    let environment_id = if let Some(app_id) = &row.application_id {
        application::Entity::find_by_id(app_id.clone()).one(db).await.ok().flatten()?.environment_id
    } else if let Some(compose_id) = &row.compose_id {
        oxploy_infra::db::entities::compose::Entity::find_by_id(compose_id.clone())
            .one(db)
            .await
            .ok()
            .flatten()?
            .environment_id
    } else {
        return None;
    };
    let environment =
        environment::Entity::find_by_id(environment_id.clone()).one(db).await.ok().flatten()?;
    Some(ResolvedHost {
        domain_host: row.host.clone(),
        application_id: row.application_id.clone(),
        project_id: environment.project_id,
        environment_id,
    })
}

async fn settings_row(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
) -> Result<Option<edge_settings::Model>, sea_orm::DbErr> {
    edge_settings::Entity::find()
        .filter(edge_settings::Column::ProjectId.eq(project_id.to_owned()))
        .one(db)
        .await
}

async fn ensure_settings_row(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
) -> Result<edge_settings::Model, ApiError> {
    if let Some(row) = settings_row(db, project_id).await? {
        return Ok(row);
    }
    let stamp = now_rfc3339();
    let row = edge_settings::ActiveModel {
        edge_settings_id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(project_id.to_owned()),
        fail_open: Set(true),
        attack_mode_enabled: Set(false),
        attack_difficulty: Set(i32::from(shield::DEFAULT_DIFFICULTY)),
        signature_mode: Set("off".to_owned()),
        geoip_path: Set(None),
        cache_enabled: Set(false),
        cache_ttl_secs: Set(3600),
        cache_version: Set(0),
        fault_inject: Set(None),
        created_at: Set(stamp.clone()),
        updated_at: Set(stamp),
    }
    .insert(db)
    .await?;
    Ok(row)
}

fn rule_definition(row: &edge_rule::Model) -> Option<RuleDefinition> {
    let expression = serde_json::from_value(row.expression.clone()).ok()?;
    let action = serde_json::from_value(row.action.clone()).ok()?;
    Some(RuleDefinition {
        id: row.edge_rule_id.clone(),
        name: row.name.clone(),
        enabled: row.enabled,
        mode: Mode::parse(&row.mode).unwrap_or(Mode::Enforce),
        environment_id: row.environment_id.clone(),
        expression,
        action,
    })
}

/// Enabled rules of a project in evaluation order, optionally narrowed
/// to one environment (`None` keeps every environment's rules: the dry
/// run of a whole project).
async fn load_rules(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
    environment_id: Option<&str>,
) -> Result<Vec<RuleDefinition>, sea_orm::DbErr> {
    let rows = edge_rule::Entity::find()
        .filter(edge_rule::Column::ProjectId.eq(project_id.to_owned()))
        .filter(edge_rule::Column::Enabled.eq(true))
        .order_by_asc(edge_rule::Column::Position)
        .order_by_asc(edge_rule::Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows
        .iter()
        .filter_map(rule_definition)
        .filter(|rule| match (environment_id, &rule.environment_id) {
            (_, None) | (None, Some(_)) => true,
            (Some(expected), Some(env)) => expected == env,
        })
        .collect())
}

async fn load_gate(
    db: &sea_orm::DatabaseConnection,
    application_id: Option<&str>,
) -> Result<Option<GateView>, sea_orm::DbErr> {
    let Some(application_id) = application_id else { return Ok(None) };
    let row = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(application_id.to_owned()))
        .filter(access_gate::Column::Enabled.eq(true))
        .one(db)
        .await?;
    Ok(row.as_ref().map(gate_view))
}

async fn load_edge(
    db: &sea_orm::DatabaseConnection,
    resolved: &ResolvedHost,
) -> Result<LoadedEdge, sea_orm::DbErr> {
    Ok(LoadedEdge {
        project_id: resolved.project_id.clone(),
        environment_id: resolved.environment_id.clone(),
        application_id: resolved.application_id.clone(),
        settings: settings_view(settings_row(db, &resolved.project_id).await?.as_ref()),
        rules: load_rules(db, &resolved.project_id, Some(&resolved.environment_id)).await?,
        gate: load_gate(db, resolved.application_id.as_deref()).await?,
    })
}

async fn record_hits(
    db: &sea_orm::DatabaseConnection,
    resolved: &ResolvedHost,
    req: &RequestView,
    hits: &[HitRecord],
) {
    for hit in hits {
        let row = edge_hit::ActiveModel {
            edge_hit_id: Set(ulid::Ulid::new().to_string()),
            project_id: Set(Some(resolved.project_id.clone())),
            application_id: Set(resolved.application_id.clone()),
            kind: Set(hit.kind.clone()),
            name: Set(hit.name.clone()),
            host: Set(Some(req.host.clone())),
            path: Set(Some(req.path.clone())),
            client_ip: Set(req.client_ip.map(|ip| ip.to_string())),
            decision: Set(hit.decision.clone()),
            created_at: Set(now_rfc3339()),
        };
        if let Err(error) = row.insert(db).await {
            warn!(error = %error, "an edge hit could not be recorded");
            return;
        }
    }
}

/// Re-write the proxy routes of every application of a project, so the
/// edge hook appears or disappears with its configuration. Best effort:
/// a server that cannot be reached keeps its routes and is logged.
pub async fn sync_project(state: &AppState, project_id: &str) {
    let environments = match environment::Entity::find()
        .filter(environment::Column::ProjectId.eq(project_id.to_owned()))
        .all(&state.db)
        .await
    {
        Ok(rows) => rows,
        Err(error) => {
            warn!(error = %error, "project environments could not be read for edge sync");
            return;
        }
    };
    let env_ids: Vec<String> = environments.into_iter().map(|env| env.environment_id).collect();
    if env_ids.is_empty() {
        return;
    }
    let apps = match application::Entity::find()
        .filter(application::Column::EnvironmentId.is_in(env_ids))
        .all(&state.db)
        .await
    {
        Ok(rows) => rows,
        Err(error) => {
            warn!(error = %error, "project applications could not be read for edge sync");
            return;
        }
    };
    for app in apps {
        proxy_sync::sync_application_proxy(&state.db, &app.application_id, &state.config.data_dir)
            .await;
    }
}
// ---------------------------------------------------------------------------
// Request reading (shared by the hook and the entry endpoints)
// ---------------------------------------------------------------------------

fn headers_map(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in headers.iter() {
        let text = value.to_str().unwrap_or_default().to_owned();
        match map.get_mut(name.as_str()) {
            Some(existing) => {
                existing.push_str(", ");
                existing.push_str(&text);
            }
            None => {
                map.insert(name.as_str().to_owned(), text);
            }
        }
    }
    map
}

/// The original request target for a cached asset.
///
/// The Traefik cache router rewrites the path to the panel endpoint with
/// `replacePath`, which appends the path it replaced as the last
/// `X-Replaced-Path` value; the query string survives the rewrite in the
/// request's own URI. Requests that arrive with Traefik's forward-auth
/// `X-Forwarded-Uri` (or directly) keep that target.
fn cache_original_uri(headers: &HeaderMap, uri: &axum::http::Uri) -> String {
    let replaced = headers
        .get_all("x-replaced-path")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .next_back();
    if let Some(path) = replaced {
        let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
        return match uri.query().filter(|query| !query.is_empty()) {
            Some(query) => format!("{path}?{query}"),
            None => path,
        };
    }
    header_str(headers, "x-forwarded-uri").map_or_else(
        || uri.path_and_query().map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned()),
        ToOwned::to_owned,
    )
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn proto_of(headers: &HeaderMap) -> &'static str {
    match header_str(headers, "x-forwarded-proto") {
        Some(proto) if proto.eq_ignore_ascii_case("http") => "http",
        _ => "https",
    }
}

fn visitor_of(client_ip: Option<IpAddr>, headers: &HeaderMap) -> String {
    let ip = client_ip.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    let agent = header_str(headers, "user-agent").unwrap_or_default();
    shield::visitor_id(&ip, agent)
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn host_of_redirect(rd: &str) -> Option<String> {
    let after = rd.split_once("://")?.1;
    let host = after.split('/').next()?;
    (!host.is_empty()).then(|| host_only(host))
}

/// A redirect target the entry may send a visitor to: a same-host path,
/// or an absolute http(s) URL on the resolved host. Anything else
/// becomes that host's root, so the entry can never bounce a visitor
/// to a third-party origin.
fn safe_redirect(rd: &str, host: &str) -> String {
    let rd = rd.trim();
    if rd.starts_with('/') && !rd.starts_with("//") {
        return rd.to_owned();
    }
    if let Some((scheme, after)) = rd.split_once("://")
        && (scheme == "http" || scheme == "https")
        && host_only(after.split('/').next().unwrap_or_default()) == host_only(host)
    {
        return rd.to_owned();
    }
    format!("https://{host}/")
}

fn set_cookie_header(name: &str, value: &str, max_age: u64, secure: bool) -> String {
    let mut cookie = format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}");
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// The GeoIP table of a file, cached by path and modification time. A
/// missing or unreadable file yields an empty table (country rules then
/// simply never match), never an error on the request path.
fn geo_table_for(path: &str) -> GeoTable {
    static CACHE: Mutex<Option<(String, Option<SystemTime>, GeoTable)>> = Mutex::new(None);
    let modified = std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
    if let Ok(guard) = CACHE.lock()
        && let Some((cached_path, cached_modified, table)) = guard.as_ref()
        && cached_path == path
        && *cached_modified == modified
    {
        return table.clone();
    }
    let table = std::fs::read_to_string(path).map_or_else(
        |error| {
            warn!(error = %error, path = %path, "the GeoIP file could not be read");
            GeoTable::default()
        },
        |text| GeoTable::parse_csv(&text),
    );
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((path.to_owned(), modified, table.clone()));
    }
    table
}

// ---------------------------------------------------------------------------
// Session identity and gate cookies
// ---------------------------------------------------------------------------

/// The signed-in panel user behind the session cookie in `headers`, with
/// their group names, when the session is live.
pub async fn session_gate_user(
    db: &sea_orm::DatabaseConnection,
    headers: &HeaderMap,
) -> Option<(String, GateUser)> {
    let cookie = header_str(headers, "cookie")?;
    let token = oxploy_auth::extract_session_token(cookie)?;
    let hash = oxploy_auth::hash_session_token(token);
    let session =
        oxploy_infra::db::services::auth::find_session_by_token(db, &hash).await.ok().flatten()?;
    if !session_checks_pass(session.is_revoked, session.expires_at, session.last_active_at) {
        return None;
    }
    let user = oxploy_infra::db::services::auth::find_user_by_id(db, &session.user_id)
        .await
        .ok()
        .flatten()?;
    if !gate_session_alive(db, &session.id).await {
        return None;
    }
    let members = user_group_member::Entity::find()
        .filter(user_group_member::Column::UserId.eq(session.user_id.clone()))
        .all(db)
        .await
        .ok()?;
    let group_ids: Vec<String> = members.into_iter().map(|member| member.group_id).collect();
    let groups = if group_ids.is_empty() {
        Vec::new()
    } else {
        match user_group::Entity::find()
            .filter(user_group::Column::Id.is_in(group_ids))
            .all(db)
            .await
        {
            Ok(rows) => rows.into_iter().map(|group| group.name).collect(),
            Err(_) => Vec::new(),
        }
    };
    Some((session.id, GateUser { email: user.email, groups }))
}

async fn gate_session_alive(db: &sea_orm::DatabaseConnection, session_id: &str) -> bool {
    let now = chrono::Utc::now().naive_utc();
    let idle_since = now
        - chrono::TimeDelta::seconds(
            i64::try_from(oxploy_domain::constants::SESSION_REFRESH_WINDOW_SECS)
                .unwrap_or(i64::MAX / 1000),
        );
    let found = db
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 AS alive FROM session s JOIN \"user\" u ON u.id = s.user_id \
             WHERE s.id = $1 AND NOT s.is_revoked AND s.expires_at > $2 \
             AND (s.last_active_at IS NULL OR s.last_active_at >= $3) \
             AND (u.banned IS NOT TRUE OR u.ban_expires <= $2) \
             AND (u.two_factor_enabled IS TRUE OR s.impersonated_by IS NOT NULL \
                  OR NOT EXISTS (SELECT 1 FROM web_server_settings w WHERE w.id = 'default' \
                      AND (w.mfa_requirement = 'everyone' \
                           OR (w.mfa_requirement = 'admins' AND u.role = 'admin'))))",
            [session_id.into(), now.into(), idle_since.into()],
        ))
        .await;
    match found {
        Ok(row) => row.is_some(),
        Err(error) => {
            warn!(error = %error, "the panel session of a gate pass could not be read");
            false
        }
    }
}

fn gate_cookie_value(
    key: &[u8],
    app_id: &str,
    session_id: &str,
    user: &GateUser,
    now: u64,
) -> String {
    shield::issue_signed(
        key,
        &format!(
            "g2|{app_id}|{session_id}|{}|{}|{now}|{}",
            user.email,
            user.groups.join(","),
            now + GATE_COOKIE_TTL_SECS
        ),
    )
}

fn handoff_token(key: &[u8], app_id: &str, session_id: &str, user: &GateUser, now: u64) -> String {
    shield::issue_signed(
        key,
        &format!(
            "h2|{app_id}|{session_id}|{}|{}|{now}|{}",
            user.email,
            user.groups.join(","),
            now + HANDOFF_TTL_SECS
        ),
    )
}

fn parse_gate_user_payload(
    payload: &str,
    kind: &str,
    now: u64,
) -> Option<(String, String, GateUser)> {
    let mut parts = payload.split('|');
    if parts.next()? != kind {
        return None;
    }
    let app_id = parts.next()?.to_owned();
    let session_id = parts.next()?.to_owned();
    let email = parts.next()?.to_owned();
    let groups_raw = parts.next().unwrap_or_default();
    let _issued: u64 = parts.next()?.parse().ok()?;
    let expires: u64 = parts.next()?.parse().ok()?;
    if now > expires {
        return None;
    }
    Some((
        app_id,
        session_id,
        GateUser {
            email,
            groups: if groups_raw.is_empty() {
                Vec::new()
            } else {
                groups_raw.split(',').map(ToOwned::to_owned).collect()
            },
        },
    ))
}

fn verify_gate_cookie(
    key: &[u8],
    headers: &HeaderMap,
    app_id: &str,
    now: u64,
) -> Option<(String, GateUser)> {
    let cookies = parse_cookies(header_str(headers, "cookie").unwrap_or_default());
    let payload = shield::verify_signed(key, cookies.get(GATE_COOKIE)?)?;
    let (cookie_app, session_id, user) = parse_gate_user_payload(&payload, "g2", now)?;
    (cookie_app == app_id).then_some((session_id, user))
}

async fn gate_cookie_user(
    db: &sea_orm::DatabaseConnection,
    key: &[u8],
    headers: &HeaderMap,
    app_id: &str,
    now: u64,
) -> Option<GateUser> {
    let (session_id, user) = verify_gate_cookie(key, headers, app_id, now)?;
    gate_session_alive(db, &session_id).await.then_some(user)
}

fn gate_outcome_for(gate: &GateView, gate_user: Option<&GateUser>) -> GateOutcome {
    match decide_gate(&gate.allow_emails, &gate.allow_groups, gate_user) {
        GateDecision::Allow => GateOutcome::Allow,
        GateDecision::Login => GateOutcome::Login,
        GateDecision::Deny => GateOutcome::Deny,
    }
}

// ---------------------------------------------------------------------------
// The challenge page
// ---------------------------------------------------------------------------

/// The proof-of-work page: the browser grinds the nonce and posts the
/// solution to the sibling solve endpoint, which sets the clearance
/// cookie and names where to go next.
pub fn challenge_page_html(challenge: &str, difficulty: u8, rd: &str) -> String {
    let token_json = serde_json::to_string(challenge).unwrap_or_default();
    let rd_json = serde_json::to_string(rd).unwrap_or_default();
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Checking your browser</title></head>
<body>
<p>Checking your browser before it reaches the app…</p>
<script>
const token = {token_json};
const difficulty = {difficulty};
const rd = {rd_json};
function leadingZeroBits(buf) {{
  const bytes = new Uint8Array(buf);
  let bits = 0;
  for (const b of bytes) {{
    if (b === 0) {{ bits += 8; continue; }}
    let x = b;
    while ((x & 0x80) === 0) {{ bits += 1; x <<= 1; }}
    break;
  }}
  return bits;
}}
async function solve() {{
  const enc = new TextEncoder();
  for (let n = 0; ; n++) {{
    const digest = await crypto.subtle.digest('SHA-256', enc.encode(token + ':' + n));
    if (leadingZeroBits(digest) >= difficulty) return n;
  }}
}}
(async () => {{
  const solution = await solve();
  const here = location.pathname;
  const solveUrl = here.includes('/edge/entry')
    ? here.replace(/\/entry$/, '/challenge/solve')
    : '/.oxploy/api/v1/edge/challenge/solve';
  const res = await fetch(solveUrl, {{
    method: 'POST',
    headers: {{ 'Content-Type': 'application/json' }},
    body: JSON.stringify({{ token, solution, rd }}),
  }});
  const data = await res.json().catch(() => ({{}}));
  location.href = data.redirect || rd || '/';
}})().catch(() => {{ document.body.textContent = 'Something went wrong. Reload the page.'; }});
</script>
</body></html>"#
    )
}

fn build_challenge_page(
    state: &AppState,
    loaded: &LoadedEdge,
    client_ip: Option<IpAddr>,
    headers: &HeaderMap,
    rd: &str,
) -> ChallengePage {
    let key = shield_key(state);
    let visitor = visitor_of(client_ip, headers);
    let mut nonce = [0u8; 16];
    {
        use rand::RngCore as _;
        rand::rng().fill_bytes(&mut nonce);
    }
    let difficulty = u8::try_from(loaded.settings.attack_difficulty.clamp(1, 24))
        .unwrap_or(shield::DEFAULT_DIFFICULTY);
    let token = shield::issue_challenge(
        &key,
        &loaded.project_id,
        &visitor,
        difficulty,
        shield::unix_now(),
        &nonce,
    );
    ChallengePage { html: challenge_page_html(&token, difficulty, rd) }
}

fn outcome_response(outcome: EdgeOutcome) -> Response {
    let status = StatusCode::from_u16(outcome.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = Response::new(axum::body::Body::from(outcome.body));
    *response.status_mut() = status;
    for (name, value) in outcome.headers {
        if let (Ok(header_name), Ok(header_value)) =
            (name.parse::<axum::http::HeaderName>(), value.parse::<axum::http::HeaderValue>())
        {
            response.headers_mut().insert(header_name, header_value);
        }
    }
    response
}

fn text_response(status: u16, body: &str) -> Response {
    let mut response = body.to_owned().into_response();
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    response
}

fn allow_response() -> Response {
    outcome_response(EdgeOutcome {
        status: 200,
        headers: vec![("X-Oxploy-Edge-Decision".to_owned(), "allow".to_owned())],
        body: String::new(),
        decision: "allow".to_owned(),
        hits: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// The forward-auth hook (public)
// ---------------------------------------------------------------------------

/// Any method on `/edge/forward-auth`: the proxies' hook (P25.S01).
///
/// Traefik and Caddy send the original request's headers plus
/// `X-Forwarded-Host/Method/Uri/Proto`; the panel decides and answers
/// for the proxy.
#[instrument(skip_all)]
pub async fn forward_auth(
    ClientIp(client_ip): ClientIp,
    State(state): State<AppState>,
    headers: HeaderMap,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> Response {
    let host_raw = header_str(&headers, "x-forwarded-host")
        .or_else(|| header_str(&headers, "host"))
        .unwrap_or_default()
        .to_owned();
    let host = host_only(&host_raw);
    let Some(resolved) = resolve_host(&state.db, &host).await else {
        // No domain row knows this host: nothing to enforce.
        return allow_response();
    };
    let settings = match settings_row(&state.db, &resolved.project_id).await {
        Ok(row) => settings_view(row.as_ref()),
        Err(error) => {
            warn!(error = %error, host = %host, "edge settings could not be read");
            SettingsView::default()
        }
    };
    let method_str =
        header_str(&headers, "x-forwarded-method").unwrap_or(method.as_str()).to_owned();
    let uri_str = header_str(&headers, "x-forwarded-uri").map_or_else(
        || uri.path_and_query().map_or_else(|| uri.path().to_owned(), |pq| pq.as_str().to_owned()),
        ToOwned::to_owned,
    );
    let cookies = parse_cookies(header_str(&headers, "cookie").unwrap_or_default());
    let mut req = RequestView::from_parts(
        &host,
        &uri_str,
        &method_str,
        Vec::new(),
        headers_map(&headers),
        cookies.clone(),
        client_ip,
    );
    if let Some(geoip_path) = &settings.geoip_path
        && let Some(ip) = req.client_ip
    {
        req.geo = geo_table_for(geoip_path).lookup(ip);
    }
    // Controllable test/ops fault injection (P25.S01, EDG-001): make the
    // hook behave as if the rule service failed, so the fail-open/closed
    // setting is exercised end to end without breaking the database.
    if settings.fault_inject.as_deref() == Some("load_error") {
        warn!(host = %host, "edge rule service fault injected");
        let (status, decision) =
            if settings.fail_open { (200, "fail_open") } else { (503, "fail_closed") };
        return outcome_response(EdgeOutcome {
            status,
            headers: vec![("X-Oxploy-Edge-Decision".to_owned(), decision.to_owned())],
            body: if settings.fail_open {
                String::new()
            } else {
                "Edge checks are unavailable.".to_owned()
            },
            decision: decision.to_owned(),
            hits: Vec::new(),
        });
    }
    let loaded = match load_edge(&state.db, &resolved).await {
        Ok(loaded) => loaded,
        Err(error) => {
            warn!(error = %error, host = %host, "edge configuration could not be loaded");
            let (status, decision) =
                if settings.fail_open { (200, "fail_open") } else { (503, "fail_closed") };
            return outcome_response(EdgeOutcome {
                status,
                headers: vec![("X-Oxploy-Edge-Decision".to_owned(), decision.to_owned())],
                body: if settings.fail_open {
                    String::new()
                } else {
                    "Edge checks are unavailable.".to_owned()
                },
                decision: decision.to_owned(),
                hits: Vec::new(),
            });
        }
    };
    let key = shield_key(&state);
    let now = shield::unix_now();
    let visitor = visitor_of(client_ip, &headers);
    let clearance = cookies.get(shield::CLEARANCE_COOKIE).is_some_and(|value| {
        shield::verify_clearance(&key, value, &loaded.project_id, &visitor, now)
    });
    let gate_outcome = match &loaded.gate {
        None => GateOutcome::Allow,
        Some(gate) => match gate.mode {
            GateMode::Panel => {
                let app_id = loaded.application_id.as_deref().unwrap_or_default();
                let cookie_user = gate_cookie_user(&state.db, &key, &headers, app_id, now).await;
                let user = match cookie_user {
                    Some(user) => Some(user),
                    None => session_gate_user(&state.db, &headers).await.map(|(_, user)| user),
                };
                gate_outcome_for(gate, user.as_ref())
            }
            GateMode::CloudflareAccess => {
                let team = gate.team_domain.clone().unwrap_or_default();
                let audience = gate.audience.clone().unwrap_or_default();
                match header_str(&headers, "cf-access-jwt-assertion") {
                    None => GateOutcome::Login,
                    Some(token) => match gate_router::cf_verify(token, &team, &audience).await {
                        Ok(user) => gate_outcome_for(gate, Some(&user)),
                        Err(error) => {
                            warn!(error = %error, "a Cloudflare Access JWT was refused");
                            GateOutcome::Forged
                        }
                    },
                }
            }
        },
    };
    let proto = proto_of(&headers);
    let rd = format!("{proto}://{host}{uri_str}");
    let gate_entry_url = format!("{ENTRY_PREFIX}/api/v1/edge/entry?rd={}", percent_encode(&rd));
    let needs_challenge = loaded.settings.attack_mode_enabled
        || loaded
            .rules
            .iter()
            .any(|rule| rule.mode == Mode::Enforce && rule.action.kind() == ActionKind::Challenge);
    let challenge =
        needs_challenge.then(|| build_challenge_page(&state, &loaded, client_ip, &headers, &rd));
    let outcome =
        decide_edge(&loaded, &req, clearance, gate_outcome, &gate_entry_url, challenge.as_ref());
    record_hits(&state.db, &resolved, &req, &outcome.hits).await;
    outcome_response(outcome)
}

// ---------------------------------------------------------------------------
// Entry, gate return/handoff, sign-out (public, on the app's origin)
// ---------------------------------------------------------------------------

/// Query of `/edge/entry`.
#[derive(Debug, Deserialize)]
pub struct EntryQuery {
    /// Where to go once in (absolute app URL or same-host path).
    pub rd: Option<String>,
    /// The application host, when `rd` carries none.
    pub host: Option<String>,
}

/// The entry (P25.S02/S03): serves the proof-of-work page when attack
/// mode asks, sends anonymous visitors to sign in (panel login or
/// Cloudflare Access), and everyone else on to `rd`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/entry",
    operation_id = "edge_entry",
    tag = "edge",
    params(("rd" = Option<String>, Query, description = "Where to go once in"), ("host" = Option<String>, Query, description = "The application host")),
    responses((status = OK, description = "Redirects to sign in or on to the app, or serves the challenge page")),
)]
pub async fn entry(
    ClientIp(client_ip): ClientIp,
    State(state): State<AppState>,
    Query(query): Query<EntryQuery>,
    headers: HeaderMap,
) -> Response {
    let rd_raw = query.rd.unwrap_or_default();
    let host = query
        .host
        .as_deref()
        .map(host_only)
        .or_else(|| host_of_redirect(&rd_raw))
        .unwrap_or_default();
    let Some(resolved) = resolve_host(&state.db, &host).await else {
        return text_response(404, "Unknown host.");
    };
    let rd = safe_redirect(&rd_raw, &host);
    let loaded = match load_edge(&state.db, &resolved).await {
        Ok(loaded) => loaded,
        Err(error) => {
            warn!(error = %error, host = %host, "edge configuration could not be loaded at the entry");
            return Redirect::to(&rd).into_response();
        }
    };
    let key = shield_key(&state);
    let now = shield::unix_now();
    if let Some(gate) = &loaded.gate {
        match gate.mode {
            GateMode::Panel => {
                let app_id = loaded.application_id.clone().unwrap_or_default();
                if gate_cookie_user(&state.db, &key, &headers, &app_id, now).await.is_none() {
                    if let Some((session_id, user)) = session_gate_user(&state.db, &headers).await {
                        match decide_gate(&gate.allow_emails, &gate.allow_groups, Some(&user)) {
                            GateDecision::Allow => {
                                let token = handoff_token(&key, &app_id, &session_id, &user, now);
                                return Redirect::to(&format!(
                                    "{ENTRY_PREFIX}/api/v1/edge/gate-handoff?token={token}&rd={}",
                                    percent_encode(&rd)
                                ))
                                .into_response();
                            }
                            GateDecision::Deny => {
                                return text_response(403, "Forbidden by the access gate.");
                            }
                            GateDecision::Login => {
                                return text_response(401, "Sign in again from the app.");
                            }
                        }
                    }
                    let back = format!(
                        "/api/v1/edge/gate-return?rd={}&app={}",
                        percent_encode(&rd),
                        app_id
                    );
                    let login = format!(
                        "{}/?next={}",
                        state.config.admin_url.trim_end_matches('/'),
                        percent_encode(&back)
                    );
                    return Redirect::to(&login).into_response();
                }
            }
            GateMode::CloudflareAccess => {
                let team = gate.team_domain.clone().unwrap_or_default();
                let audience = gate.audience.clone().unwrap_or_default();
                match header_str(&headers, "cf-access-jwt-assertion") {
                    None => {
                        return Redirect::to(&format!(
                            "https://{team}/cdn-cgi/access/login/{host}?redirect_url={}",
                            percent_encode(&rd)
                        ))
                        .into_response();
                    }
                    Some(token) => match gate_router::cf_verify(token, &team, &audience).await {
                        Ok(user) => {
                            if gate_outcome_for(gate, Some(&user)) != GateOutcome::Allow {
                                return text_response(403, "Forbidden by the access gate.");
                            }
                        }
                        Err(error) => {
                            warn!(error = %error, "a Cloudflare Access JWT was refused at the entry");
                            return text_response(403, "Forbidden by the access gate.");
                        }
                    },
                }
            }
        }
    }
    let cookies = parse_cookies(header_str(&headers, "cookie").unwrap_or_default());
    let visitor = visitor_of(client_ip, &headers);
    let clearance = cookies.get(shield::CLEARANCE_COOKIE).is_some_and(|value| {
        shield::verify_clearance(&key, value, &loaded.project_id, &visitor, now)
    });
    if loaded.settings.attack_mode_enabled && !clearance {
        let page = build_challenge_page(&state, &loaded, client_ip, &headers, &rd);
        let mut response = axum::response::Html(page.html).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
        );
        return response;
    }
    Redirect::to(&rd).into_response()
}

/// Query of `/edge/gate-return` and `/edge/gate-handoff`.
#[derive(Debug, Deserialize)]
pub struct GateReturnQuery {
    /// Where to go once in.
    pub rd: Option<String>,
    /// The gated application (`gate-return` only).
    pub app: Option<String>,
    /// The handoff token (`gate-handoff` only).
    pub token: Option<String>,
}

/// After the panel sign-in (P25.S03): the panel session is present on
/// this (panel) origin, so check the allow-list and mint the handoff
/// token that plants the gate cookie on the application's origin.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/gate-return",
    operation_id = "edge_gate_return",
    tag = "edge",
    params(("rd" = Option<String>, Query, description = "Where to go once in"), ("app" = Option<String>, Query, description = "The gated application")),
    responses((status = OK, description = "Redirects to the app-host handoff")),
)]
pub async fn gate_return(
    State(state): State<AppState>,
    Query(query): Query<GateReturnQuery>,
    headers: HeaderMap,
) -> Response {
    let rd_raw = query.rd.unwrap_or_default();
    let host = host_of_redirect(&rd_raw).unwrap_or_default();
    let rd = safe_redirect(&rd_raw, &host);
    let Some((session_id, user)) = session_gate_user(&state.db, &headers).await else {
        let login = format!("{}/", state.config.admin_url.trim_end_matches('/'));
        return Redirect::to(&login).into_response();
    };
    let Some(app_id) = query.app.as_deref().filter(|app| !app.is_empty()) else {
        return text_response(400, "Missing application.");
    };
    let gate_row = match access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(app_id.to_owned()))
        .filter(access_gate::Column::Enabled.eq(true))
        .one(&state.db)
        .await
    {
        Ok(row) => row,
        Err(error) => {
            warn!(error = %error, "the access gate could not be read");
            return text_response(500, "The access gate could not be read.");
        }
    };
    let Some(gate_row) = gate_row else {
        return text_response(404, "No access gate on this application.");
    };
    let gate = gate_view(&gate_row);
    if decide_gate(&gate.allow_emails, &gate.allow_groups, Some(&user)) != GateDecision::Allow {
        return text_response(403, "Forbidden by the access gate.");
    }
    let key = shield_key(&state);
    let token = handoff_token(&key, app_id, &session_id, &user, shield::unix_now());
    let proto = rd.split_once("://").map_or("https", |(scheme, _)| scheme);
    Redirect::to(&format!(
        "{proto}://{host}{ENTRY_PREFIX}/api/v1/edge/gate-handoff?token={token}&rd={}",
        percent_encode(&rd)
    ))
    .into_response()
}

/// The handoff landing on the application's origin (P25.S03): verify
/// the token, plant the gate cookie, and send the visitor on to `rd`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/gate-handoff",
    operation_id = "edge_gate_handoff",
    tag = "edge",
    params(("token" = Option<String>, Query, description = "The handoff token"), ("rd" = Option<String>, Query, description = "Where to go once in")),
    responses((status = OK, description = "Plants the gate cookie and redirects on")),
)]
pub async fn gate_handoff(
    State(state): State<AppState>,
    Query(query): Query<GateReturnQuery>,
    headers: HeaderMap,
) -> Response {
    let expired = || text_response(401, "This sign-in link has expired. Start again from the app.");
    let Some(token) = query.token.as_deref() else { return expired() };
    let key = shield_key(&state);
    let now = shield::unix_now();
    let Some(payload) = shield::verify_signed(&key, token) else { return expired() };
    let Some((app_id, session_id, user)) = parse_gate_user_payload(&payload, "h2", now) else {
        return expired();
    };
    if !gate_session_alive(&state.db, &session_id).await {
        return expired();
    }
    let cookie = gate_cookie_value(&key, &app_id, &session_id, &user, now);
    let rd_raw = query.rd.unwrap_or_default();
    let host = host_of_redirect(&rd_raw).unwrap_or_default();
    let rd = safe_redirect(&rd_raw, &host);
    let mut response = Redirect::to(&rd).into_response();
    let secure = proto_of(&headers) == "https";
    if let Ok(value) = set_cookie_header(GATE_COOKIE, &cookie, GATE_COOKIE_TTL_SECS, secure)
        .parse::<axum::http::HeaderValue>()
    {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

/// Query of `/edge/gate-sign-out`.
#[derive(Debug, Deserialize)]
pub struct SignOutQuery {
    /// Where to go after signing out.
    pub rd: Option<String>,
}

/// Sign out of the gated app on this origin (P25.S03).
///
/// Clears the gate and clearance cookies. For a Cloudflare Access gate
/// the team logout URL (from the gate's sign-out endpoint) also ends
/// the Cloudflare session for every gated app on the team domain.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/gate-sign-out",
    operation_id = "edge_gate_sign_out",
    tag = "edge",
    params(("rd" = Option<String>, Query, description = "Where to go after signing out")),
    responses((status = OK, description = "Clears the gate cookies and redirects")),
)]
pub async fn gate_sign_out(
    State(state): State<AppState>,
    Query(query): Query<SignOutQuery>,
    headers: HeaderMap,
) -> Response {
    let rd_raw = query.rd.unwrap_or_default();
    let host = host_of_redirect(&rd_raw).unwrap_or_default();
    let target = if rd_raw.is_empty() {
        state.config.admin_url.clone()
    } else {
        safe_redirect(&rd_raw, &host)
    };
    let mut response = Redirect::to(&target).into_response();
    let secure = proto_of(&headers) == "https";
    for name in [GATE_COOKIE, shield::CLEARANCE_COOKIE] {
        if let Ok(value) = set_cookie_header(name, "", 0, secure).parse::<axum::http::HeaderValue>()
        {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

// ---------------------------------------------------------------------------
// Challenge issue/solve (public)
// ---------------------------------------------------------------------------

/// Query of `GET /edge/challenge`.
#[derive(Debug, Deserialize)]
pub struct ChallengeQuery {
    /// The application host being protected.
    pub host: String,
}

/// Issue a challenge for API clients and scripts (P25.S02): the browser
/// page embeds the same token; either way the solve endpoint is the
/// only way to a clearance cookie.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/challenge",
    operation_id = "edge_challenge_issue",
    tag = "edge",
    params(("host" = String, Query, description = "The protected application host")),
    responses((status = OK, description = "A fresh proof-of-work challenge")),
)]
pub async fn challenge_issue(
    ClientIp(client_ip): ClientIp,
    State(state): State<AppState>,
    Query(query): Query<ChallengeQuery>,
    headers: HeaderMap,
) -> Response {
    let host = host_only(&query.host);
    let Some(resolved) = resolve_host(&state.db, &host).await else {
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "unknown host"})))
            .into_response();
    };
    let loaded = match load_edge(&state.db, &resolved).await {
        Ok(loaded) => loaded,
        Err(error) => {
            warn!(error = %error, "edge configuration could not be loaded for a challenge");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": "edge checks unavailable"})),
            )
                .into_response();
        }
    };
    if !loaded.settings.attack_mode_enabled {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "attack mode is off for this host"})),
        )
            .into_response();
    }
    let key = shield_key(&state);
    let visitor = visitor_of(client_ip, &headers);
    let mut nonce = [0u8; 16];
    {
        use rand::RngCore as _;
        rand::rng().fill_bytes(&mut nonce);
    }
    let difficulty = u8::try_from(loaded.settings.attack_difficulty.clamp(1, 24))
        .unwrap_or(shield::DEFAULT_DIFFICULTY);
    let token = shield::issue_challenge(
        &key,
        &loaded.project_id,
        &visitor,
        difficulty,
        shield::unix_now(),
        &nonce,
    );
    Json(serde_json::json!({
        "token": token,
        "difficulty": difficulty,
        "cookie_name": shield::CLEARANCE_COOKIE,
        "solve_url": "/api/v1/edge/challenge/solve",
    }))
    .into_response()
}

/// Request body of `POST /edge/challenge/solve`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SolveRequest {
    /// The challenge token.
    pub token: String,
    /// The grinding nonce that solves it.
    pub solution: u64,
    /// Where to go next (the answer names a same-host target).
    pub rd: Option<String>,
}

/// Redeem a solved challenge (P25.S02): verify signature, binding,
/// expiry and work, then set the clearance cookie.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/edge/challenge/solve",
    operation_id = "edge_challenge_solve",
    tag = "edge",
    request_body = SolveRequest,
    responses((status = OK, description = "The clearance cookie is set")),
)]
pub async fn challenge_solve(
    ClientIp(client_ip): ClientIp,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SolveRequest>,
) -> Response {
    let Some(scope) = shield::challenge_scope(&body.token) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error": "malformed token"})))
            .into_response();
    };
    let key = shield_key(&state);
    let visitor = visitor_of(client_ip, &headers);
    let now = shield::unix_now();
    match shield::redeem_challenge(&key, &body.token, body.solution, &scope, &visitor, now) {
        Ok(clearance) => {
            let rd_raw = body.rd.unwrap_or_default();
            let host = host_of_redirect(&rd_raw).unwrap_or_default();
            let redirect =
                if host.is_empty() { "/".to_owned() } else { safe_redirect(&rd_raw, &host) };
            let mut response =
                Json(serde_json::json!({"ok": true, "redirect": redirect})).into_response();
            let secure = proto_of(&headers) == "https";
            if let Ok(value) = set_cookie_header(
                shield::CLEARANCE_COOKIE,
                &clearance,
                shield::CLEARANCE_TTL_SECS,
                secure,
            )
            .parse::<axum::http::HeaderValue>()
            {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            response
        }
        Err(error) => {
            (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error": error.to_string()})))
                .into_response()
        }
    }
}

// ---------------------------------------------------------------------------
// Asset cache (P25.S04, EDG-009): proxy-level cached body
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct CacheEntry {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
    stored_at: std::time::Instant,
    ttl_secs: u64,
}

#[derive(Default)]
struct AssetCache {
    map: std::collections::HashMap<String, CacheEntry>,
    total_bytes: usize,
}

static ASSET_CACHE: std::sync::OnceLock<std::sync::Mutex<AssetCache>> = std::sync::OnceLock::new();

fn asset_cache() -> &'static std::sync::Mutex<AssetCache> {
    ASSET_CACHE.get_or_init(|| std::sync::Mutex::new(AssetCache::default()))
}

fn cache_key(project_id: &str, version: i64, host: &str, uri: &str) -> String {
    format!("{project_id}\0{version}\0{host}\0{uri}")
}

fn cache_lookup(key: &str) -> Option<CacheEntry> {
    let entry = {
        let mut guard = asset_cache().lock().ok()?;
        let entry = guard.map.get(key)?.clone();
        if entry.stored_at.elapsed().as_secs() > entry.ttl_secs {
            guard.total_bytes = guard.total_bytes.saturating_sub(entry.body.len());
            guard.map.remove(key);
            drop(guard);
            return None;
        }
        drop(guard);
        entry
    };
    Some(entry)
}

fn cache_store(key: String, entry: CacheEntry) {
    const MAX_ENTRIES: usize = 256;
    const MAX_BODY: usize = 4 * 1024 * 1024;
    const MAX_TOTAL: usize = 64 * 1024 * 1024;
    if entry.body.len() > MAX_BODY {
        return;
    }
    let Ok(mut guard) = asset_cache().lock() else { return };
    let now = std::time::Instant::now();
    let expired: Vec<String> = guard
        .map
        .iter()
        .filter(|(_, v)| now.duration_since(v.stored_at).as_secs() > v.ttl_secs)
        .map(|(k, _)| k.clone())
        .collect();
    for k in expired {
        if let Some(v) = guard.map.remove(&k) {
            guard.total_bytes = guard.total_bytes.saturating_sub(v.body.len());
        }
    }
    while guard.map.len() >= MAX_ENTRIES || guard.total_bytes + entry.body.len() > MAX_TOTAL {
        let Some(oldest) =
            guard.map.iter().min_by_key(|(_, v)| v.stored_at).map(|(k, _)| k.clone())
        else {
            break;
        };
        if let Some(v) = guard.map.remove(&oldest) {
            guard.total_bytes = guard.total_bytes.saturating_sub(v.body.len());
        }
    }
    guard.total_bytes += entry.body.len();
    guard.map.insert(key, entry);
}

fn cache_response(entry: &CacheEntry, hit: bool) -> Response {
    let mut response = Response::new(axum::body::Body::from(entry.body.clone()));
    *response.status_mut() = StatusCode::from_u16(entry.status).unwrap_or(StatusCode::OK);
    if let Some(ct) = &entry.content_type
        && let Ok(value) = ct.parse::<axum::http::HeaderValue>()
    {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    let cache_name = if hit { "HIT" } else { "MISS" };
    if let Ok(value) = cache_name.parse::<axum::http::HeaderValue>() {
        response.headers_mut().insert("x-oxploy-cache", value);
    }
    response
}

async fn origin_for_host(
    db: &sea_orm::DatabaseConnection,
    resolved: &ResolvedHost,
) -> Option<String> {
    let row = domain::Entity::find()
        .filter(domain::Column::Host.eq(resolved.domain_host.clone()))
        .filter(domain::Column::Enabled.eq(true))
        .one(db)
        .await
        .ok()
        .flatten()?;
    let app_id = row.application_id.as_deref()?;
    let app = application::Entity::find_by_id(app_id.to_owned()).one(db).await.ok().flatten()?;
    let port = row.port.unwrap_or(80);
    let service = row.service_name.clone().unwrap_or_else(|| format!("oxploy-{}", app.app_name));
    Some(format!("http://{service}:{port}"))
}

async fn fetch_origin(
    origin: &str,
    uri: &str,
    method_str: &str,
    headers: &HeaderMap,
    host: &str,
    cache_headers: Option<(i64, i32)>,
) -> Result<(u16, Option<String>, Vec<u8>), String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let build = |url: &str| {
        let mut req_builder = match method_str.to_ascii_uppercase().as_str() {
            "HEAD" => client.head(url),
            _ => client.get(url),
        };
        if let Some(ua) = header_str(headers, "user-agent") {
            req_builder = req_builder.header("user-agent", ua);
        }
        if let Some(accept) = header_str(headers, "accept") {
            req_builder = req_builder.header("accept", accept);
        }
        req_builder = req_builder.header("host", host);
        if let Some((version, ttl)) = cache_headers {
            req_builder = req_builder.header("x-oxploy-cache-version", version.to_string());
            req_builder = req_builder
                .header("x-oxploy-cache-control", format!("public, max-age={}", ttl.max(0)));
        }
        // Prevent the proxy cache router from looping this fetch back to us.
        req_builder = req_builder.header("x-oxploy-cache-fetch", "origin");
        req_builder
    };
    // Try the origin service directly (same docker network). If that fails
    // (e.g. panel not attached to the app's overlay network), fall back to
    // fetching through the local traefik proxy with the Host header; the
    // cache router excludes X-Oxploy-Cache-Fetch so this does not loop.
    let direct_url = format!("{origin}{uri}");
    let internal = header_str(headers, "x-oxploy-cache-fetch") == Some("origin");
    let upstream = match build(&direct_url).send().await {
        Ok(r) => r,
        Err(first_err) => {
            if internal {
                return Err(first_err.to_string());
            }
            let mut last_err = first_err.to_string();
            let mut result = None;
            // Optional override for environments where the panel cannot reach
            // swarm service DNS (e.g. e2e panel runs on the host). The value is
            // the proxy base URL (http://host:port); the request is sent there
            // with the original Host header and a loop-break header.
            let mut proxies: Vec<String> = Vec::new();
            if let Ok(v) = std::env::var("OXPLOY_EDGE_CACHE_ORIGIN_URL") {
                let v = v.trim().trim_end_matches('/').to_owned();
                if v.starts_with("http://") || v.starts_with("https://") {
                    proxies.push(v);
                }
            }
            proxies.push("http://oxploy-traefik:80".to_owned());
            proxies.push("http://traefik:80".to_owned());
            // E2e/host-process topology: panel runs on host, traefik is port-mapped.
            // Discover a host-mapped traefik port via docker.
            if let Ok(out) = std::process::Command::new("docker")
                .args(["ps", "--format", "{{.Names}} {{.Ports}}"])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if !line.contains("dind") {
                        continue;
                    }
                    // look for 0.0.0.0:PORT->80/tcp
                    for part in line.split_whitespace() {
                        if let Some((left, right)) = part.split_once("->")
                            && right.starts_with("80/tcp")
                            && let Some(port) = left.rsplit(':').next()
                            && port.chars().all(|c| c.is_ascii_digit())
                            && !port.is_empty()
                        {
                            proxies.push(format!("http://127.0.0.1:{port}"));
                        }
                    }
                }
            }
            for proxy_base in proxies {
                let url = format!("{proxy_base}{uri}");
                match build(&url).send().await {
                    Ok(r) => {
                        result = Some(r);
                        break;
                    }
                    Err(e) => {
                        last_err = e.to_string();
                    }
                }
            }
            result.ok_or(last_err)?
        }
    };
    let status = upstream.status().as_u16();
    let content_type = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());
    let body = upstream.bytes().await.unwrap_or_default().to_vec();
    Ok((status, content_type, body))
}

fn origin_response(
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
    cache: &str,
) -> Response {
    let mut response = Response::new(axum::body::Body::from(body));
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    if let Some(ct) = content_type
        && let Ok(v) = ct.parse::<axum::http::HeaderValue>()
    {
        response.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = cache.parse::<axum::http::HeaderValue>() {
        response.headers_mut().insert("x-oxploy-cache", v);
    }
    response
}

/// Proxy-level asset cache (P25.S04, EDG-009): serves cached static
/// asset bodies before the origin when the project's cache is on.
///
/// The edge decision runs first, so a blocked/gated/challenged request is
/// never served from cache. Cache key includes project, version, host
/// and URI, so purge-on-deploy (version bump) and project boundaries
/// prevent stale or cross-project leakage.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/cache",
    operation_id = "edge_cache",
    tag = "edge",
    responses((status = OK, description = "Cached asset response or fetched origin response")),
)]
pub async fn cache(
    ClientIp(client_ip): ClientIp,
    State(state): State<AppState>,
    headers: HeaderMap,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> Response {
    let host_raw = header_str(&headers, "x-forwarded-host")
        .or_else(|| header_str(&headers, "host"))
        .unwrap_or_default()
        .to_owned();
    let host = host_only(&host_raw);
    let Some(resolved) = resolve_host(&state.db, &host).await else {
        return text_response(404, "Unknown host.");
    };
    let settings = match settings_row(&state.db, &resolved.project_id).await {
        Ok(row) => settings_view(row.as_ref()),
        Err(error) => {
            warn!(error = %error, host = %host, "edge settings could not be read for cache");
            return text_response(503, "Edge checks are unavailable.");
        }
    };
    let method_str =
        header_str(&headers, "x-forwarded-method").unwrap_or(method.as_str()).to_owned();
    let uri_str = cache_original_uri(&headers, &uri);
    let cookies = parse_cookies(header_str(&headers, "cookie").unwrap_or_default());
    let mut req = RequestView::from_parts(
        &host,
        &uri_str,
        &method_str,
        Vec::new(),
        headers_map(&headers),
        cookies.clone(),
        client_ip,
    );
    if let Some(geoip_path) = &settings.geoip_path
        && let Some(ip) = req.client_ip
    {
        req.geo = geo_table_for(geoip_path).lookup(ip);
    }

    let cache_headers = (settings.cache_enabled && is_static_asset(&req.path))
        .then_some((settings.cache_version, settings.cache_ttl_secs));
    if settings.fault_inject.as_deref() == Some("load_error") {
        warn!(host = %host, "edge rule service fault injected (cache)");
        let (status, decision) =
            if settings.fail_open { (200, "fail_open") } else { (503, "fail_closed") };
        if status != 200 {
            return outcome_response(EdgeOutcome {
                status,
                headers: vec![("X-Oxploy-Edge-Decision".to_owned(), decision.to_owned())],
                body: "Edge checks are unavailable.".to_owned(),
                decision: decision.to_owned(),
                hits: Vec::new(),
            });
        }
        // fail-open: bypass cache, proxy to origin
        if let Some(origin) = origin_for_host(&state.db, &resolved).await {
            return match fetch_origin(
                &origin,
                &uri_str,
                &method_str,
                &headers,
                &host,
                cache_headers,
            )
            .await
            {
                Ok((s, ct, b)) => origin_response(s, ct, b, "BYPASS"),
                Err(error) => {
                    warn!(error = %error, "cache bypass origin fetch failed");
                    text_response(502, "Origin fetch failed.")
                }
            };
        }
        return text_response(502, "No origin.");
    }

    let loaded = match load_edge(&state.db, &resolved).await {
        Ok(loaded) => loaded,
        Err(error) => {
            warn!(error = %error, host = %host, "edge configuration could not be loaded for cache");
            let (status, decision) =
                if settings.fail_open { (200, "fail_open") } else { (503, "fail_closed") };
            if status != 200 {
                return outcome_response(EdgeOutcome {
                    status,
                    headers: vec![("X-Oxploy-Edge-Decision".to_owned(), decision.to_owned())],
                    body: "Edge checks are unavailable.".to_owned(),
                    decision: decision.to_owned(),
                    hits: Vec::new(),
                });
            }
            if let Some(origin) = origin_for_host(&state.db, &resolved).await {
                return match fetch_origin(
                    &origin,
                    &uri_str,
                    &method_str,
                    &headers,
                    &host,
                    cache_headers,
                )
                .await
                {
                    Ok((s, ct, b)) => origin_response(s, ct, b, "BYPASS"),
                    Err(error) => {
                        warn!(error = %error, "cache bypass origin fetch failed");
                        text_response(502, "Origin fetch failed.")
                    }
                };
            }
            return text_response(502, "No origin.");
        }
    };

    let key = shield_key(&state);
    let now = shield::unix_now();
    let visitor = visitor_of(client_ip, &headers);
    let clearance = cookies.get(shield::CLEARANCE_COOKIE).is_some_and(|value| {
        shield::verify_clearance(&key, value, &loaded.project_id, &visitor, now)
    });
    let gate_outcome = match &loaded.gate {
        None => GateOutcome::Allow,
        Some(gate) => match gate.mode {
            GateMode::Panel => {
                let app_id = loaded.application_id.as_deref().unwrap_or_default();
                let cookie_user = gate_cookie_user(&state.db, &key, &headers, app_id, now).await;
                let user = match cookie_user {
                    Some(user) => Some(user),
                    None => session_gate_user(&state.db, &headers).await.map(|(_, user)| user),
                };
                gate_outcome_for(gate, user.as_ref())
            }
            GateMode::CloudflareAccess => match header_str(&headers, "cf-access-jwt-assertion") {
                None => GateOutcome::Login,
                Some(token) => {
                    let team = gate.team_domain.clone().unwrap_or_default();
                    let audience = gate.audience.clone().unwrap_or_default();
                    match gate_router::cf_verify(token, &team, &audience).await {
                        Ok(user) => gate_outcome_for(gate, Some(&user)),
                        Err(_) => GateOutcome::Forged,
                    }
                }
            },
        },
    };
    let proto = proto_of(&headers);
    let rd = format!("{proto}://{host}{uri_str}");
    let gate_entry_url = format!("{ENTRY_PREFIX}/api/v1/edge/entry?rd={}", percent_encode(&rd));
    let needs_challenge = loaded.settings.attack_mode_enabled
        || loaded
            .rules
            .iter()
            .any(|rule| rule.mode == Mode::Enforce && rule.action.kind() == ActionKind::Challenge);
    let challenge =
        needs_challenge.then(|| build_challenge_page(&state, &loaded, client_ip, &headers, &rd));
    let outcome =
        decide_edge(&loaded, &req, clearance, gate_outcome, &gate_entry_url, challenge.as_ref());
    record_hits(&state.db, &resolved, &req, &outcome.hits).await;
    if !(outcome.status == 200 && outcome.decision == "allow") && outcome.decision != "rewrite" {
        return outcome_response(outcome);
    }

    let internal_fetch = header_str(&headers, "x-oxploy-cache-fetch") == Some("origin");
    let cacheable = !internal_fetch
        && loaded.settings.cache_enabled
        && is_static_asset(&req.path)
        && (method_str.eq_ignore_ascii_case("GET") || method_str.eq_ignore_ascii_case("HEAD"));
    let Some(origin) = origin_for_host(&state.db, &resolved).await else {
        return text_response(502, "No origin.");
    };
    if cacheable {
        let ckey = cache_key(&loaded.project_id, loaded.settings.cache_version, &host, &uri_str);
        if let Some(entry) = cache_lookup(&ckey) {
            return cache_response(&entry, true);
        }
        match fetch_origin(&origin, &uri_str, &method_str, &headers, &host, cache_headers).await {
            Ok((status, content_type, body)) => {
                if (200..300).contains(&status) {
                    let entry = CacheEntry {
                        status,
                        content_type,
                        body,
                        stored_at: std::time::Instant::now(),
                        ttl_secs: u64::try_from(loaded.settings.cache_ttl_secs.max(0)).unwrap_or(0),
                    };
                    cache_store(ckey, entry.clone());
                    return cache_response(&entry, false);
                }
                return origin_response(status, content_type, body, "BYPASS");
            }
            Err(error) => {
                warn!(error = %error, "cache origin fetch failed");
                return text_response(502, "Cache origin fetch failed.");
            }
        }
    }
    match fetch_origin(&origin, &uri_str, &method_str, &headers, &host, cache_headers).await {
        Ok((status, content_type, body)) => origin_response(status, content_type, body, "BYPASS"),
        Err(error) => {
            warn!(error = %error, "cache bypass origin fetch failed");
            text_response(502, "Origin fetch failed.")
        }
    }
}

// ---------------------------------------------------------------------------
// Authenticated: rules, settings, dry run, hits, purge, catalogue
// ---------------------------------------------------------------------------

/// A rule as the API returns it, with its plain-English description.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RuleResponse {
    /// The id.
    pub id: String,
    /// The project id.
    pub project_id: String,
    /// The environment id.
    pub environment_id: Option<String>,
    /// The name.
    pub name: String,
    /// The enabled.
    pub enabled: bool,
    /// The mode.
    pub mode: String,
    /// The expression.
    #[schema(value_type = Object)]
    pub expression: serde_json::Value,
    /// The action.
    #[schema(value_type = Object)]
    pub action: serde_json::Value,
    /// The description.
    pub description: String,
    /// The position.
    pub position: i32,
    /// The created at.
    pub created_at: String,
    /// The updated at.
    pub updated_at: String,
}

fn rule_response(row: &edge_rule::Model) -> RuleResponse {
    let description = rule_definition(row).map_or_else(String::new, |rule| describe_rule(&rule));
    RuleResponse {
        id: row.edge_rule_id.clone(),
        project_id: row.project_id.clone(),
        environment_id: row.environment_id.clone(),
        name: row.name.clone(),
        enabled: row.enabled,
        mode: row.mode.clone(),
        expression: row.expression.clone(),
        action: row.action.clone(),
        description,
        position: row.position,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

async fn require_project(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
) -> Result<(), ApiError> {
    oxploy_infra::db::entities::project::Entity::find_by_id(project_id.to_owned())
        .one(db)
        .await?
        .map(|_| ())
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))
}

fn validation_error(field: &str, messages: Vec<String>) -> ApiError {
    ApiError::Validation { fields: std::collections::HashMap::from([(field.to_owned(), messages)]) }
}

fn parse_group(value: &serde_json::Value) -> Result<oxploy_domain::edge::Group, ApiError> {
    serde_json::from_value(value.clone()).map_err(|error| {
        validation_error("expression", vec![format!("the expression is not a rule group: {error}")])
    })
}

fn parse_action(value: &serde_json::Value) -> Result<oxploy_domain::edge::Action, ApiError> {
    serde_json::from_value(value.clone()).map_err(|error| {
        validation_error("action", vec![format!("the action is not valid: {error}")])
    })
}

fn validate_or_422(
    name: &str,
    expression: &oxploy_domain::edge::Group,
    action: &oxploy_domain::edge::Action,
) -> Result<(), ApiError> {
    let issues = validate_rule(name, expression, action);
    if issues.is_empty() {
        return Ok(());
    }
    let mut fields: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for issue in issues {
        let key = if issue.node_id.is_empty() { "rule".to_owned() } else { issue.node_id };
        fields.entry(key).or_default().push(issue.message);
    }
    Err(ApiError::Validation { fields })
}

/// Request body of a rule create/update.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RuleRequest {
    /// The rule name (shown in the UI and the description).
    pub name: String,
    /// The environment the rule applies to; `null`/absent for every
    /// environment of the project.
    #[serde(default)]
    /// The environment id.
    pub environment_id: Option<String>,
    /// Whether the rule runs.
    #[serde(default)]
    /// The enabled.
    pub enabled: Option<bool>,
    /// `enforce` or `log_only`.
    #[serde(default)]
    /// The mode.
    pub mode: Option<String>,
    /// The match expression (a root group), in the domain wire format.
    #[schema(value_type = Object)]
    /// The expression.
    pub expression: serde_json::Value,
    /// What a match does, tagged by `type`.
    #[schema(value_type = Object)]
    /// The action.
    pub action: serde_json::Value,
    /// Evaluation order (lower first); appended at the end when absent.
    #[serde(default)]
    /// The position.
    pub position: Option<i32>,
}

fn parse_mode(mode: Option<&str>) -> Result<Mode, ApiError> {
    match mode {
        None | Some("enforce") => Ok(Mode::Enforce),
        Some("log_only") => Ok(Mode::LogOnly),
        Some(other) => {
            Err(validation_error("mode", vec![format!("'{other}' is not enforce or log_only")]))
        }
    }
}

/// `GET /projects/{id}/edge-rules`: the project's rules in evaluation
/// order, each with its plain-English description.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/edge-rules",
    operation_id = "edge_list_edge_rules",
    tag = "edge",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<RuleResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_rules(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<RuleResponse>>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let rows = edge_rule::Entity::find()
        .filter(edge_rule::Column::ProjectId.eq(id.clone()))
        .order_by_asc(edge_rule::Column::Position)
        .order_by_asc(edge_rule::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(rows.iter().map(rule_response).collect()))
}

/// `POST /projects/{id}/edge-rules`: create a rule. A bad rule is a
/// `422` with the issues by node id, never a stored mistake.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    post,
    path = "/projects/{id}/edge-rules",
    operation_id = "edge_create_edge_rule",
    tag = "edge",
    params(("id" = String, Path)),
    request_body = RuleRequest,
    responses((status = OK, body = RuleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RuleRequest>,
) -> Result<Json<RuleResponse>, ApiError> {
    auth.require_permission(PermAction::Create, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let mut expression = parse_group(&body.expression)?;
    assign_ids(&mut expression);
    let action = parse_action(&body.action)?;
    validate_or_422(&body.name, &expression, &action)?;
    let mode = parse_mode(body.mode.as_deref())?;
    let count = edge_rule::Entity::find()
        .filter(edge_rule::Column::ProjectId.eq(id.clone()))
        .all(&state.db)
        .await?
        .len();
    if count >= oxploy_domain::edge::limits::RULES_PER_PROJECT {
        return Err(validation_error(
            "rules",
            vec![format!(
                "a project holds at most {} rules",
                oxploy_domain::edge::limits::RULES_PER_PROJECT
            )],
        ));
    }
    let stamp = now_rfc3339();
    let row = edge_rule::ActiveModel {
        edge_rule_id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(id.clone()),
        environment_id: Set(body.environment_id.clone()),
        name: Set(body.name.trim().to_owned()),
        enabled: Set(body.enabled.unwrap_or(true)),
        mode: Set(mode.as_str().to_owned()),
        expression: Set(serde_json::to_value(&expression).unwrap_or_default()),
        action: Set(serde_json::to_value(&action).unwrap_or_default()),
        position: Set(body.position.unwrap_or_else(|| i32::try_from(count).unwrap_or(i32::MAX))),
        created_at: Set(stamp.clone()),
        updated_at: Set(stamp),
    }
    .insert(&state.db)
    .await?;
    sync_project(&state, &id).await;
    Ok(Json(rule_response(&row)))
}

async fn find_rule(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
    rule_id: &str,
) -> Result<edge_rule::Model, ApiError> {
    edge_rule::Entity::find()
        .filter(edge_rule::Column::ProjectId.eq(project_id.to_owned()))
        .filter(edge_rule::Column::EdgeRuleId.eq(rule_id.to_owned()))
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("edge rule {rule_id} not found")))
}

/// `GET /projects/{id}/edge-rules/{rule_id}`.
#[instrument(skip_all, fields(project_id = %id, rule_id = %rule_id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/edge-rules/{rule_id}",
    operation_id = "edge_get_edge_rule",
    tag = "edge",
    params(("id" = String, Path), ("rule_id" = String, Path)),
    responses((status = OK, body = RuleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, rule_id)): Path<(String, String)>,
) -> Result<Json<RuleResponse>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    Ok(Json(rule_response(&find_rule(&state.db, &id, &rule_id).await?)))
}

/// `PATCH /projects/{id}/edge-rules/{rule_id}`: the merged rule is
/// validated as a whole, so a bad edit is a `422` and nothing changes.
#[instrument(skip_all, fields(project_id = %id, rule_id = %rule_id))]
#[utoipa::path(
    patch,
    path = "/projects/{id}/edge-rules/{rule_id}",
    operation_id = "edge_update_edge_rule",
    tag = "edge",
    params(("id" = String, Path), ("rule_id" = String, Path)),
    request_body = RuleRequest,
    responses((status = OK, body = RuleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, rule_id)): Path<(String, String)>,
    Json(body): Json<RuleRequest>,
) -> Result<Json<RuleResponse>, ApiError> {
    auth.require_permission(PermAction::Update, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let existing = find_rule(&state.db, &id, &rule_id).await?;
    let mut expression = parse_group(&body.expression)?;
    assign_ids(&mut expression);
    let action = parse_action(&body.action)?;
    validate_or_422(&body.name, &expression, &action)?;
    let mode = parse_mode(body.mode.as_deref().or(Some(existing.mode.as_str())))?;
    let mut active: edge_rule::ActiveModel = existing.into();
    active.name = Set(body.name.trim().to_owned());
    if let Some(environment_id) = &body.environment_id {
        active.environment_id = Set(Some(environment_id.clone()));
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    active.mode = Set(mode.as_str().to_owned());
    active.expression = Set(serde_json::to_value(&expression).unwrap_or_default());
    active.action = Set(serde_json::to_value(&action).unwrap_or_default());
    if let Some(position) = body.position {
        active.position = Set(position);
    }
    active.updated_at = Set(now_rfc3339());
    let updated = active.update(&state.db).await?;
    sync_project(&state, &id).await;
    Ok(Json(rule_response(&updated)))
}

/// Request body for deleting a rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeleteRuleRequest {
    /// Must be `true`.
    pub confirm: bool,
}

/// `DELETE /projects/{id}/edge-rules/{rule_id}`.
#[instrument(skip_all, fields(project_id = %id, rule_id = %rule_id))]
#[utoipa::path(
    delete,
    path = "/projects/{id}/edge-rules/{rule_id}",
    operation_id = "edge_delete_edge_rule",
    tag = "edge",
    params(("id" = String, Path), ("rule_id" = String, Path)),
    request_body = DeleteRuleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, rule_id)): Path<(String, String)>,
    Json(body): Json<DeleteRuleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(PermAction::Delete, ResourceType::Project)?;
    if !body.confirm {
        return Err(ApiError::BadRequest("confirm must be true".to_owned()));
    }
    require_project(&state.db, &id).await?;
    let existing = find_rule(&state.db, &id, &rule_id).await?;
    edge_rule::Entity::delete_by_id(existing.edge_rule_id).exec(&state.db).await?;
    sync_project(&state, &id).await;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// One name/value pair of a dry-run sample.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SamplePair {
    /// The name.
    pub name: String,
    /// The value.
    pub value: String,
}

/// A sample request for the dry run.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
#[derive(utoipa::ToSchema)]
pub struct SampleRequest {
    /// The host.
    pub host: Option<String>,
    /// The path.
    pub path: Option<String>,
    /// The method.
    pub method: Option<String>,
    /// The query.
    pub query: Vec<SamplePair>,
    /// The headers.
    pub headers: Vec<SamplePair>,
    /// The cookies.
    pub cookies: Vec<SamplePair>,
    /// The client ip.
    pub client_ip: Option<String>,
    /// The country.
    pub country: Option<String>,
    /// The continent.
    pub continent: Option<String>,
    /// The asn.
    pub asn: Option<String>,
    /// The hosting provider.
    pub hosting_provider: Option<bool>,
    /// The ja4.
    pub ja4: Option<String>,
    /// The bot class.
    pub bot_class: Option<String>,
}

/// Request body of the dry run.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EvaluateRequest {
    /// The sample.
    pub sample: SampleRequest,
    /// Narrow to one environment; absent evaluates every rule.
    #[serde(default)]
    /// The environment id.
    pub environment_id: Option<String>,
}

fn sample_view(sample: &SampleRequest) -> RequestView {
    let raw_query = sample
        .query
        .iter()
        .map(|pair| format!("{}={}", percent_encode(&pair.name), percent_encode(&pair.value)))
        .collect::<Vec<_>>()
        .join("&");
    let path = sample.path.clone().unwrap_or_else(|| "/".to_owned());
    let uri = if raw_query.is_empty() { path } else { format!("{path}?{raw_query}") };
    let mut view = RequestView::from_parts(
        sample.host.as_deref().unwrap_or_default(),
        &uri,
        sample.method.as_deref().unwrap_or("GET"),
        sample.query.iter().map(|pair| (pair.name.clone(), pair.value.clone())).collect(),
        sample.headers.iter().map(|pair| (pair.name.clone(), pair.value.clone())).collect(),
        sample.cookies.iter().map(|pair| (pair.name.clone(), pair.value.clone())).collect(),
        sample.client_ip.as_deref().and_then(|ip| ip.parse().ok()),
    );
    view.geo = oxploy_domain::edge::GeoFacts {
        country: sample.country.as_ref().map(|country| country.to_ascii_uppercase()),
        continent: sample.continent.as_ref().map(|continent| continent.to_ascii_uppercase()),
        asn: sample.asn.clone(),
        hosting: sample.hosting_provider.unwrap_or(false),
    };
    view.ja4.clone_from(&sample.ja4);
    view.bot_class.clone_from(&sample.bot_class);
    view
}

/// The dry-run answer: the evaluation and the plain-English rule that matched.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EvaluateResponse {
    /// The evaluation outcome.
    #[schema(value_type = Object)]
    pub evaluation: serde_json::Value,
    /// The plain-English description of the matched rule, when one matched.
    pub matched_description: Option<String>,
}

/// `POST /projects/{id}/edge-rules/evaluate`: the dry run. It calls the
/// same evaluator the forward-auth hook calls, over the stored rules,
/// so the answer it gives is the answer the proxy will act on.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    post,
    path = "/projects/{id}/edge-rules/evaluate",
    operation_id = "edge_evaluate_edge_rules",
    tag = "edge",
    params(("id" = String, Path)),
    request_body = EvaluateRequest,
    responses((status = OK, body = EvaluateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn evaluate_rules_endpoint(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<EvaluateRequest>,
) -> Result<Json<EvaluateResponse>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let rules = load_rules(&state.db, &id, body.environment_id.as_deref()).await?;
    let evaluation = evaluate_rules(&rules, &sample_view(&body.sample));
    let description = evaluation
        .matched_rule_id
        .as_ref()
        .and_then(|matched| rules.iter().find(|rule| &rule.id == matched))
        .map(describe_rule);
    Ok(Json(EvaluateResponse {
        evaluation: serde_json::to_value(&evaluation).unwrap_or_default(),
        matched_description: description,
    }))
}

/// Request body of the validate preview.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ValidateRuleRequest {
    /// The name.
    pub name: String,
    #[schema(value_type = Object)]
    /// The expression.
    pub expression: serde_json::Value,
    #[schema(value_type = Object)]
    /// The action.
    pub action: serde_json::Value,
}

/// The validate preview answer.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ValidateRuleResponse {
    /// Whether the rule passed validation.
    pub valid: bool,
    /// The issues found, each naming its node and message.
    #[schema(value_type = Vec<Object>)]
    pub issues: Vec<serde_json::Value>,
}

/// `POST /projects/{id}/edge-rules/validate`: the issues a rule would
/// get, without storing it (the form's live feedback).
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    post,
    path = "/projects/{id}/edge-rules/validate",
    operation_id = "edge_validate_edge_rule",
    tag = "edge",
    params(("id" = String, Path)),
    request_body = ValidateRuleRequest,
    responses((status = OK, body = ValidateRuleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn validate_rule_endpoint(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ValidateRuleRequest>,
) -> Result<Json<ValidateRuleResponse>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let mut expression = parse_group(&body.expression)?;
    assign_ids(&mut expression);
    let action = parse_action(&body.action)?;
    let issues = validate_rule(&body.name, &expression, &action);
    let valid = issues.is_empty();
    Ok(Json(ValidateRuleResponse {
        valid,
        issues: serde_json::to_value(&issues)
            .ok()
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default(),
    }))
}

/// Edge settings as the API returns them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = EdgeSettingsResponse)]
pub struct SettingsResponse {
    /// The fail open.
    pub fail_open: bool,
    /// The attack mode enabled.
    pub attack_mode_enabled: bool,
    /// The attack difficulty.
    pub attack_difficulty: i32,
    /// The signature mode.
    pub signature_mode: String,
    /// The geoip path.
    pub geoip_path: Option<String>,
    /// The cache enabled.
    pub cache_enabled: bool,
    /// The cache ttl secs.
    pub cache_ttl_secs: i32,
    /// The cache version.
    pub cache_version: i64,
    /// Controllable test/ops fault injection (P25.S01, EDG-001).
    pub fault_inject: Option<String>,
}

fn settings_response(view: &SettingsView) -> SettingsResponse {
    SettingsResponse {
        fail_open: view.fail_open,
        attack_mode_enabled: view.attack_mode_enabled,
        attack_difficulty: view.attack_difficulty,
        signature_mode: view.signature_mode.clone(),
        geoip_path: view.geoip_path.clone(),
        cache_enabled: view.cache_enabled,
        cache_ttl_secs: view.cache_ttl_secs,
        cache_version: view.cache_version,
        fault_inject: view.fault_inject.clone(),
    }
}

/// `GET /projects/{id}/edge-settings`.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/edge-settings",
    operation_id = "edge_get_edge_settings",
    tag = "edge",
    params(("id" = String, Path)),
    responses((status = OK, body = SettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SettingsResponse>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let row = settings_row(&state.db, &id).await?;
    Ok(Json(settings_response(&settings_view(row.as_ref()))))
}

/// Request body of a settings update (every field optional).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateSettingsRequest {
    #[serde(default)]
    /// The fail open.
    pub fail_open: Option<bool>,
    #[serde(default)]
    /// The attack mode enabled.
    pub attack_mode_enabled: Option<bool>,
    #[serde(default)]
    /// The attack difficulty.
    pub attack_difficulty: Option<i32>,
    /// `off`, `log_only` or `block`.
    #[serde(default)]
    /// The signature mode.
    pub signature_mode: Option<String>,
    /// GeoIP CSV path the country rules read (`""` clears it).
    #[serde(default)]
    /// The geoip path.
    pub geoip_path: Option<String>,
    #[serde(default)]
    /// The cache enabled.
    pub cache_enabled: Option<bool>,
    #[serde(default)]
    /// The cache ttl secs.
    pub cache_ttl_secs: Option<i32>,
    /// Controllable test/ops fault injection (P25.S01, EDG-001):
    /// `"load_error"` simulates a rule-service failure; empty clears it.
    #[serde(default)]
    /// The fault inject.
    pub fault_inject: Option<String>,
}

/// `PUT /projects/{id}/edge-settings`.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    put,
    path = "/projects/{id}/edge-settings",
    operation_id = "edge_update_edge_settings",
    tag = "edge",
    params(("id" = String, Path)),
    request_body = UpdateSettingsRequest,
    responses((status = OK, body = SettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<SettingsResponse>, ApiError> {
    auth.require_permission(PermAction::Update, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    if let Some(difficulty) = body.attack_difficulty
        && !(1..=24).contains(&difficulty)
    {
        return Err(validation_error(
            "attack_difficulty",
            vec!["the difficulty must be between 1 and 24".to_owned()],
        ));
    }
    if let Some(mode) = &body.signature_mode
        && !matches!(mode.as_str(), "off" | "log_only" | "block")
    {
        return Err(validation_error(
            "signature_mode",
            vec!["the mode must be off, log_only or block".to_owned()],
        ));
    }
    if let Some(ttl) = body.cache_ttl_secs
        && !(0..=31_536_000).contains(&ttl)
    {
        return Err(validation_error(
            "cache_ttl_secs",
            vec!["the TTL must be between 0 and 31536000 seconds".to_owned()],
        ));
    }
    if let Some(fault) = &body.fault_inject
        && !fault.is_empty()
        && fault != "load_error"
    {
        return Err(validation_error(
            "fault_inject",
            vec![r#"fault_inject must be empty or "load_error""#.to_owned()],
        ));
    }
    let existing = ensure_settings_row(&state.db, &id).await?;
    let mut active: edge_settings::ActiveModel = existing.into();
    if let Some(fail_open) = body.fail_open {
        active.fail_open = Set(fail_open);
    }
    if let Some(attack) = body.attack_mode_enabled {
        active.attack_mode_enabled = Set(attack);
    }
    if let Some(difficulty) = body.attack_difficulty {
        active.attack_difficulty = Set(difficulty);
    }
    if let Some(mode) = body.signature_mode {
        active.signature_mode = Set(mode);
    }
    if let Some(path) = &body.geoip_path {
        active.geoip_path = Set((!path.trim().is_empty()).then(|| path.trim().to_owned()));
    }
    if let Some(cache) = body.cache_enabled {
        active.cache_enabled = Set(cache);
    }
    if let Some(ttl) = body.cache_ttl_secs {
        active.cache_ttl_secs = Set(ttl);
    }
    if let Some(fault) = body.fault_inject {
        active.fault_inject = Set((!fault.is_empty()).then_some(fault));
    }
    active.updated_at = Set(now_rfc3339());
    let updated = active.update(&state.db).await?;
    sync_project(&state, &id).await;
    Ok(Json(settings_response(&settings_view(Some(&updated)))))
}

/// Query of `GET /projects/{id}/edge-hits`.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct HitsQuery {
    /// The limit.
    pub limit: Option<u64>,
}

/// One recorded edge hit.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HitResponse {
    /// The id.
    pub id: String,
    /// The application id.
    pub application_id: Option<String>,
    /// The kind.
    pub kind: String,
    /// The name.
    pub name: String,
    /// The host.
    pub host: Option<String>,
    /// The path.
    pub path: Option<String>,
    /// The client ip.
    pub client_ip: Option<String>,
    /// The decision.
    pub decision: String,
    /// The created at.
    pub created_at: String,
}

/// `GET /projects/{id}/edge-hits`: recent recorded matches, newest first.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/edge-hits",
    operation_id = "edge_list_edge_hits",
    tag = "edge",
    params(("id" = String, Path), HitsQuery),
    responses((status = OK, body = Vec<HitResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_hits(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HitsQuery>,
) -> Result<Json<Vec<HitResponse>>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let rows = edge_hit::Entity::find()
        .filter(edge_hit::Column::ProjectId.eq(id.clone()))
        .order_by_desc(edge_hit::Column::CreatedAt)
        .limit(limit)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| HitResponse {
                id: row.edge_hit_id,
                application_id: row.application_id,
                kind: row.kind,
                name: row.name,
                host: row.host,
                path: row.path,
                client_ip: row.client_ip,
                decision: row.decision,
                created_at: row.created_at,
            })
            .collect(),
    ))
}

/// The cache purge answer.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PurgeCacheResponse {
    /// The new cache version.
    pub cache_version: i64,
    /// When the purge happened, in RFC 3339.
    pub purged_at: String,
}

/// `POST /projects/{id}/edge-cache/purge`: bump the project's cache
/// version (new cache answers carry it, so caches keying on it drop
/// the old assets) and record the purge.
#[instrument(skip_all, fields(project_id = %id))]
#[utoipa::path(
    post,
    path = "/projects/{id}/edge-cache/purge",
    operation_id = "edge_purge_edge_cache",
    tag = "edge",
    params(("id" = String, Path)),
    responses((status = OK, body = PurgeCacheResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn purge_cache(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PurgeCacheResponse>, ApiError> {
    auth.require_permission(PermAction::Update, ResourceType::Project)?;
    require_project(&state.db, &id).await?;
    let existing = ensure_settings_row(&state.db, &id).await?;
    let version = existing.cache_version + 1;
    let mut active: edge_settings::ActiveModel = existing.into();
    active.cache_version = Set(version);
    active.updated_at = Set(now_rfc3339());
    active.update(&state.db).await?;
    let hit = edge_hit::ActiveModel {
        edge_hit_id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(Some(id.clone())),
        application_id: Set(None),
        kind: Set("cache_purge".to_owned()),
        name: Set(format!("version {version}")),
        host: Set(None),
        path: Set(None),
        client_ip: Set(None),
        decision: Set("purged".to_owned()),
        created_at: Set(now_rfc3339()),
    };
    if let Err(error) = hit.insert(&state.db).await {
        warn!(error = %error, "a cache purge could not be recorded");
    }
    Ok(Json(PurgeCacheResponse { cache_version: version, purged_at: now_rfc3339() }))
}

/// One signature of the known-exploit catalogue.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SignatureResponse {
    /// Short name, for logs and the UI.
    pub name: &'static str,
    /// The family it belongs to.
    pub category: &'static str,
    /// Lowercase substrings matched against the normalized path.
    pub path_contains: &'static [&'static str],
    /// Lowercase substrings matched against the user agent.
    pub user_agent_contains: &'static [&'static str],
}

/// The known-exploit catalogue.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SignaturesResponse {
    /// Every known signature.
    pub signatures: Vec<SignatureResponse>,
}

/// `GET /edge/signatures`: the known-exploit catalogue (EDG-004).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/edge/signatures",
    operation_id = "edge_list_signatures",
    tag = "edge",
    responses((status = OK, body = SignaturesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_signatures(auth: AuthUser) -> Result<Json<SignaturesResponse>, ApiError> {
    auth.require_permission(PermAction::Read, ResourceType::Project)?;
    let signatures = oxploy_domain::signatures::SIGNATURES
        .iter()
        .map(|signature| SignatureResponse {
            name: signature.name,
            category: signature.category,
            path_contains: signature.path_contains,
            user_agent_contains: signature.user_agent_contains,
        })
        .collect();
    Ok(Json(SignaturesResponse { signatures }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_domain::edge::{Combinator, Condition, Field, Group, Operator};

    fn loaded() -> LoadedEdge {
        LoadedEdge {
            project_id: "proj1".to_owned(),
            environment_id: "env1".to_owned(),
            application_id: Some("app1".to_owned()),
            settings: SettingsView::default(),
            rules: Vec::new(),
            gate: None,
        }
    }

    fn view(path: &str) -> RequestView {
        RequestView::from_parts(
            "app.example.com",
            path,
            "GET",
            Vec::new(),
            std::collections::BTreeMap::new(),
            std::collections::BTreeMap::new(),
            Some("203.0.113.9".parse().expect("ip")),
        )
    }

    #[test]
    fn signature_block_and_log_modes() {
        let mut config = loaded();
        config.settings.signature_mode = "block".to_owned();
        let outcome = decide_edge(&config, &view("/.env"), false, GateOutcome::Allow, "", None);
        assert_eq!(outcome.status, 403);
        assert_eq!(outcome.decision, "signature_block");
        assert!(outcome.hits.iter().any(|hit| hit.name == "env-file"));
        config.settings.signature_mode = "log_only".to_owned();
        let outcome = decide_edge(&config, &view("/.env"), false, GateOutcome::Allow, "", None);
        assert_eq!(outcome.status, 200, "log-only logs and allows");
        assert!(outcome.hits.iter().any(|hit| hit.kind == "signature"));
        config.settings.signature_mode = "off".to_owned();
        let outcome = decide_edge(&config, &view("/.env"), false, GateOutcome::Allow, "", None);
        assert_eq!(outcome.status, 200);
        assert!(outcome.hits.is_empty());
    }

    #[test]
    fn gate_outcomes_map_to_answers() {
        let mut config = loaded();
        config.gate = Some(GateView {
            mode: GateMode::Panel,
            provider_id: None,
            team_domain: None,
            audience: None,
            allow_emails: vec!["ada@example.com".to_owned()],
            allow_groups: Vec::new(),
        });
        let login = decide_edge(
            &config,
            &view("/"),
            true,
            GateOutcome::Login,
            "/.oxploy/api/v1/edge/entry?rd=x",
            None,
        );
        assert_eq!(login.status, 401);
        assert_eq!(login.decision, "gate_login");
        let denied = decide_edge(&config, &view("/"), true, GateOutcome::Deny, "", None);
        assert_eq!(denied.status, 403);
        let forged = decide_edge(&config, &view("/"), true, GateOutcome::Forged, "", None);
        assert_eq!(forged.status, 403);
        let allowed = decide_edge(&config, &view("/"), true, GateOutcome::Allow, "", None);
        assert_eq!(allowed.status, 200);
    }

    #[test]
    fn attack_mode_challenges_until_clearance() {
        let mut config = loaded();
        config.settings.attack_mode_enabled = true;
        let page = ChallengePage { html: "<html>challenge</html>".to_owned() };
        let challenged =
            decide_edge(&config, &view("/"), false, GateOutcome::Allow, "", Some(&page));
        assert_eq!(challenged.status, 401);
        assert_eq!(challenged.decision, "challenge");
        let cleared = decide_edge(&config, &view("/"), true, GateOutcome::Allow, "", Some(&page));
        assert_eq!(cleared.status, 200);
    }

    #[test]
    fn cache_headers_only_for_static_assets_when_enabled() {
        let mut config = loaded();
        config.settings.cache_enabled = true;
        config.settings.cache_version = 7;
        config.settings.cache_ttl_secs = 60;
        let asset = decide_edge(&config, &view("/app.js"), false, GateOutcome::Allow, "", None);
        assert!(
            asset
                .headers
                .iter()
                .any(|(name, value)| name == "X-Oxploy-Cache-Version" && value == "7")
        );
        assert!(
            asset
                .headers
                .iter()
                .any(|(name, value)| name == "X-Oxploy-Cache-Control"
                    && value.contains("max-age=60"))
        );
        let page = decide_edge(&config, &view("/"), false, GateOutcome::Allow, "", None);
        assert!(!page.headers.iter().any(|(name, _)| name == "X-Oxploy-Cache-Version"));
    }

    #[test]
    fn rule_block_wins_over_gate_login() {
        let mut config = loaded();
        config.rules = vec![RuleDefinition {
            id: "r1".to_owned(),
            name: "no-admin".to_owned(),
            enabled: true,
            mode: Mode::Enforce,
            environment_id: None,
            expression: Group {
                id: "root".to_owned(),
                combinator: Combinator::All,
                children: vec![oxploy_domain::edge::Expression::Condition(Condition {
                    id: "c1".to_owned(),
                    field: Field::Path,
                    key: None,
                    op: Operator::StartsWith,
                    values: vec!["/admin".to_owned()],
                    case_insensitive: false,
                })],
            },
            action: oxploy_domain::edge::Action::Block { status: 403, body: String::new() },
        }];
        config.gate = Some(GateView {
            mode: GateMode::Panel,
            provider_id: None,
            team_domain: None,
            audience: None,
            allow_emails: Vec::new(),
            allow_groups: Vec::new(),
        });
        let outcome =
            decide_edge(&config, &view("/admin"), false, GateOutcome::Login, "/entry", None);
        assert_eq!(outcome.decision, "block");
        assert_eq!(outcome.status, 403);
    }

    #[test]
    fn safe_redirect_stays_on_host() {
        assert_eq!(safe_redirect("/dash", "app.example.com"), "/dash");
        assert_eq!(
            safe_redirect("https://app.example.com/x?y=1", "app.example.com"),
            "https://app.example.com/x?y=1"
        );
        assert_eq!(
            safe_redirect("https://evil.example/phish", "app.example.com"),
            "https://app.example.com/"
        );
        assert_eq!(safe_redirect("//evil.example", "app.example.com"), "https://app.example.com/");
        assert_eq!(
            safe_redirect("javascript:alert(1)", "app.example.com"),
            "https://app.example.com/"
        );
    }

    #[test]
    fn cache_uri_uses_the_replaced_path_and_keeps_query() {
        let mut headers = HeaderMap::new();
        headers.insert("x-replaced-path", "/static/app.js".parse().unwrap());
        let uri: axum::http::Uri = "/api/v1/edge/cache?v=2".parse().unwrap();
        assert_eq!(cache_original_uri(&headers, &uri), "/static/app.js?v=2");
        let mut spoofed = HeaderMap::new();
        spoofed.append("x-replaced-path", "/spoofed".parse().unwrap());
        spoofed.append("x-replaced-path", "/static/real.css".parse().unwrap());
        let plain: axum::http::Uri = "/api/v1/edge/cache".parse().unwrap();
        assert_eq!(cache_original_uri(&spoofed, &plain), "/static/real.css");
        let mut forwarded = HeaderMap::new();
        forwarded.insert("x-forwarded-uri", "/static/app.js?x=1".parse().unwrap());
        assert_eq!(cache_original_uri(&forwarded, &plain), "/static/app.js?x=1");
    }
}
