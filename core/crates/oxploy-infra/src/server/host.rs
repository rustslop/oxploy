//! The host views of a server (SRV-026, SRV-027): its processes, and the
//! journal of the units Oxploy allows reading.
//!
//! Every view runs on the server of a [`ServerContext`]: through the session
//! of a remote server, or in the shell of the panel host for the local one.
//! The processes are read from `/proc` twice, a second apart, so that the
//! share of a CPU each used in that second can be told; nothing but the shell
//! and the tools every distribution has is needed. The journal is read with
//! `journalctl`, for the units of [`LOG_UNITS`] alone: a unit is passed to it
//! as one of that list and never as a request gave it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::InfraError;
use crate::process::{ProcessExecutor, ProcessOutput};
use crate::server::ServerContext;
use crate::server::security::{SUDO_PREAMBLE, first_line, reason, split_sections};

/// The units of a server whose journal Oxploy reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogUnit {
    /// The unit without `.service`, as the API names it.
    pub name: &'static str,
    /// What it does, for the list.
    pub description: &'static str,
}

/// The fixed allow-list of units whose journal can be read: what a server of
/// Oxploy runs, and what Oxploy configures on it.
pub const LOG_UNITS: &[LogUnit] = &[
    LogUnit { name: "docker", description: "The Docker daemon" },
    LogUnit { name: "containerd", description: "The container runtime Docker uses" },
    LogUnit { name: "ssh", description: "The OpenSSH server, as Debian and Ubuntu name it" },
    LogUnit { name: "sshd", description: "The OpenSSH server, as Fedora, RHEL and Arch name it" },
    LogUnit { name: "fail2ban", description: "The bans of addresses that failed to log in" },
    LogUnit { name: "ufw", description: "The firewall" },
    LogUnit {
        name: "unattended-upgrades",
        description: "The automatic security updates of Debian and Ubuntu",
    },
    LogUnit {
        name: "dnf-automatic",
        description: "The automatic security updates of Fedora and RHEL",
    },
    LogUnit { name: "cloudflared", description: "The Cloudflare Tunnel connector" },
    LogUnit { name: "traefik", description: "The reverse proxy, where it runs as a service" },
    LogUnit { name: "caddy", description: "The reverse proxy, where it runs as a service" },
    LogUnit { name: "nginx", description: "A reverse proxy brought by hand" },
    LogUnit { name: "cloud-init", description: "The first start of a cloud server" },
    LogUnit { name: "cloud-final", description: "The script of a cloud server's first start" },
];

/// Returns the unit of [`LOG_UNITS`] that `unit` names, with its `.service`
/// or without it; `None` for any other unit.
#[must_use]
pub fn log_unit(unit: &str) -> Option<&'static LogUnit> {
    let name = unit.trim();
    let name = name.strip_suffix(".service").unwrap_or(name);
    LOG_UNITS.iter().find(|entry| entry.name == name)
}

/// Why a host view was not read.
#[derive(Debug, thiserror::Error)]
#[allow(clippy::large_enum_variant)]
pub enum HostError {
    /// The server stands against the request, or has nothing to read, and
    /// the message says why.
    #[error("{0}")]
    Refused(String),
    /// The server was asked and did not answer what was asked for.
    #[error("{0}")]
    Failed(String),
    /// The server could not be reached.
    #[error(transparent)]
    Infra(#[from] InfraError),
}

/// Run a script on the server of `ctx`, whatever it exits with.
async fn exec(ctx: &ServerContext, script: &str) -> Result<ProcessOutput, InfraError> {
    ctx.executor().exec(&format!("{SUDO_PREAMBLE}\n{script}")).await
}

/// One process of a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    /// The id of the process.
    pub pid: u32,
    /// The id of the process that started it; `0` for the one the kernel started.
    pub parent: u32,
    /// The user the process runs as, by name where the server knows one.
    pub user: String,
    /// The state of the process, as the kernel's letter: `R` running, `S`
    /// sleeping, `D` waiting for disk, `Z` a zombie, `T` stopped.
    pub state: String,
    /// The name of the program, as the kernel keeps it.
    pub name: String,
    /// The command the process was started with; empty for a thread of the
    /// kernel, whose `name` is all there is.
    pub command: String,
    /// The share of one CPU the process used in the second the list was read
    /// for: a process using two whole CPUs shows `200`.
    pub cpu_percent: f64,
    /// The memory the process holds in the RAM of the server.
    pub memory_bytes: u64,
    /// The threads of the process.
    pub threads: u32,
    /// The CPU time the process has used since it began, in seconds.
    pub cpu_seconds: f64,
}

/// The processes of a server, the ones that used the most CPU first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessList {
    /// The processes, at most as many as were asked for.
    pub processes: Vec<Process>,
    /// How many processes the server had when the list was read.
    pub total: usize,
}

/// The script that reads the processes of a server out of `/proc`. It reads
/// the CPU time of every process twice, a second apart, keeps the
/// `__LIMIT__` that used the most, and reads the name and the command of
/// those alone, a command cut at 1024 characters.
const PROCESSES_SCRIPT: &str = r#"
LIMIT=__LIMIT__
PAGE=$(getconf PAGESIZE 2>/dev/null || echo 4096)
TCK=$(getconf CLK_TCK 2>/dev/null || echo 100)
sample() {
    for f in /proc/[0-9]*/stat; do
        [ -r "$f" ] || continue
        { read -r line < "$f"; } 2>/dev/null || continue
        pid=${f#/proc/}
        pid=${pid%/stat}
        # The name of the program sits in parentheses and may hold spaces: the state follows the last one
        rest=${line##*) }
        set -- $rest
        [ $# -ge 22 ] || continue
        echo "$pid $2 $1 $(($12 + $13)) ${22:-0} ${18:-0}"
    done
}
read -r up0 _ < /proc/uptime
A=$(sample)
sleep 1
read -r up1 _ < /proc/uptime
B=$(sample)
TOP=$(
    {
        awk '/^Uid:/ { p = FILENAME; sub(/^\/proc\//, "", p); sub(/\/status$/, "", p); print p, $2 }' /proc/[0-9]*/status 2>/dev/null
        echo '<<a'
        printf '%s\n' "$A"
        echo '<<b'
        printf '%s\n' "$B"
    } | awk '
        $1 ~ /^<</ { part = substr($1, 3); next }
        part == "" { uid[$1] = $2; next }
        part == "a" { before[$1] = $4; next }
        { printf "%s|%s|%s|%s|%s|%s|%s|%s\n", $1, $2, (uid[$1] == "" ? "?" : uid[$1]), $3, $5, $6, ($1 in before ? $4 - before[$1] : 0), $4 }
    ' | sort -t '|' -k 7,7nr -k 5,5nr | head -n "$LIMIT"
)
echo '<<meta'
echo "$PAGE $TCK $up0 $up1 $(printf '%s\n' "$B" | grep -c '^[0-9]')"
echo '<<process'
printf '%s\n' "$TOP" | while IFS='|' read -r pid ppid uid state rss threads ticks used; do
    [ -n "$pid" ] || continue
    user=$(id -nu "$uid" 2>/dev/null) || user=$uid
    name=""
    { read -r name < "/proc/$pid/comm"; } 2>/dev/null
    # The process exited between the two samples and this read: leave it out
    # rather than return a row with no name.
    [ -n "$name" ] || continue
    cmd=$(tr '\000\n' '  ' < "/proc/$pid/cmdline" 2>/dev/null | head -c 1024)
    printf '%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\n' "$pid" "$ppid" "$user" "$state" "$rss" "$threads" "$ticks" "$used" "$name" "$cmd"
done
"#;

/// Read the processes of the server of `ctx`: the `limit` that used the most
/// CPU in the second the list was read for, or the most memory where they
/// used none, with the share of a CPU each used.
#[instrument(skip_all, fields(local = ctx.is_local(), limit))]
#[allow(clippy::future_not_send)]
pub async fn processes(ctx: &ServerContext, limit: usize) -> Result<ProcessList, HostError> {
    let limit = limit.max(1);
    let output = exec(ctx, &PROCESSES_SCRIPT.replace("__LIMIT__", &limit.to_string())).await?;
    if output.exit_code != 0 {
        return Err(HostError::Failed(reason(&output)));
    }
    let sections = split_sections(&output.stdout);
    let meta: Vec<f64> = first_line(&sections, "meta")
        .unwrap_or_default()
        .split_whitespace()
        .map(|number| number.parse::<f64>().unwrap_or(0.0))
        .collect();
    let page_size = meta.first().copied().unwrap_or(4096.0);
    let clock_ticks = meta.get(1).copied().unwrap_or(100.0);
    let elapsed = meta.get(3).copied().unwrap_or(1.0) - meta.get(2).copied().unwrap_or(0.0);
    let elapsed = if elapsed > 0.0 { elapsed } else { 1.0 };
    let total = usize::try_from(whole(meta.get(4).copied().unwrap_or(0.0))).unwrap_or(0);

    let mut processes: Vec<Process> = sections
        .get("process")
        .into_iter()
        .flatten()
        .filter_map(|line| {
            // `pid|parent|user|state|rss in pages|threads|ticks in the second|ticks since the start|name|command`
            let mut fields = line.splitn(10, '|');
            let pid = fields.next()?.parse::<u32>().ok()?;
            let parent = fields.next()?.parse::<u32>().ok()?;
            let user = fields.next()?.to_owned();
            let state = fields.next()?.to_owned();
            let pages = fields.next()?.parse::<f64>().ok()?;
            let threads = fields.next()?.parse::<u32>().ok()?;
            let ticks = fields.next()?.parse::<f64>().ok()?;
            let all_ticks = fields.next()?.parse::<f64>().ok()?;
            let name = fields.next().unwrap_or_default().trim().to_owned();
            let command = fields.next().unwrap_or_default().trim().to_owned();
            Some(Process {
                pid,
                parent,
                user,
                state,
                name,
                command,
                cpu_percent: ticks / clock_ticks / elapsed * 100.0,
                memory_bytes: whole(pages * page_size),
                threads,
                cpu_seconds: all_ticks / clock_ticks,
            })
        })
        .collect();
    processes.sort_by(|a, b| {
        b.cpu_percent.total_cmp(&a.cpu_percent).then(b.memory_bytes.cmp(&a.memory_bytes))
    });

    Ok(ProcessList { processes, total })
}

/// What the server says of one unit of the allow-list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogUnitStatus {
    /// The unit without `.service`, as the API names it.
    pub unit: String,
    /// What it does.
    pub description: String,
    /// Whether the server has the unit; `None` where the server has no
    /// systemd to ask.
    pub loaded: Option<bool>,
    /// Whether it runs, as systemd says: `active`, `inactive`, `failed` or
    /// another of its states; `None` where there is no systemd to ask, or
    /// where the server has no such unit.
    pub active: Option<String>,
}

/// The units of the allow-list on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogUnits {
    /// Whether the server has `journalctl`.
    pub available: bool,
    /// Why there is nothing to read, where that is so.
    pub message: Option<String>,
    /// The units of the allow-list, each with what the server says of it.
    pub units: Vec<LogUnitStatus>,
}

/// The script that says whether the server has `journalctl` and what systemd
/// knows of the units of the allow-list. `__UNITS__` is replaced by their
/// names with `.service`, a space between each.
const LOG_UNITS_SCRIPT: &str = r#"
if ! command -v journalctl >/dev/null 2>&1; then
    echo '<<missing'
    echo 'journald is not on this server: it logs nowhere this can read'
    exit 0
fi
echo '<<units'
if command -v systemctl >/dev/null 2>&1; then
    $SUDO systemctl show -p Id,LoadState,ActiveState -- __UNITS__ 2>/dev/null || true
fi
"#;

/// Read what the server of `ctx` has of the units whose journal can be read.
///
/// A server without `journalctl` is an answer and not a failure: `available`
/// is false and `message` says so.
#[instrument(skip_all, fields(local = ctx.is_local()))]
#[allow(clippy::future_not_send)]
pub async fn log_units(ctx: &ServerContext) -> Result<LogUnits, HostError> {
    let units =
        LOG_UNITS.iter().map(|unit| format!("{}.service", unit.name)).collect::<Vec<_>>().join(" ");
    let output = exec(ctx, &LOG_UNITS_SCRIPT.replace("__UNITS__", &units)).await?;
    if output.exit_code != 0 {
        return Err(HostError::Failed(reason(&output)));
    }
    let stdout = &output.stdout;
    if let Some(message) = first_line(&split_sections(stdout), "missing") {
        return Ok(LogUnits {
            available: false,
            message: Some(message.to_owned()),
            units: LOG_UNITS
                .iter()
                .map(|unit| LogUnitStatus {
                    unit: unit.name.to_owned(),
                    description: unit.description.to_owned(),
                    loaded: None,
                    active: None,
                })
                .collect(),
        });
    }

    let mut known: HashMap<&str, (bool, String)> = HashMap::new();
    let mut current: Option<&str> = None;
    for line in stdout.lines().map(str::trim) {
        if let Some(id) = line.strip_prefix("Id=") {
            current = Some(id);
            known.entry(id).or_insert((false, String::new()));
        }
        let Some(id) = current else {
            continue;
        };
        if let Some(loaded) = line.strip_prefix("LoadState=")
            && let Some(entry) = known.get_mut(id)
        {
            entry.0 = loaded != "not-found" && loaded != "error" && !loaded.is_empty();
        }
        if let Some(active) = line.strip_prefix("ActiveState=")
            && let Some(entry) = known.get_mut(id)
        {
            active.clone_into(&mut entry.1);
        }
    }
    let asked = !known.is_empty();
    let status = LOG_UNITS
        .iter()
        .map(|unit| {
            let found = known.get(format!("{}.service", unit.name).as_str());
            LogUnitStatus {
                unit: unit.name.to_owned(),
                description: unit.description.to_owned(),
                loaded: asked.then(|| found.is_some_and(|(loaded, _)| *loaded)),
                active: found.and_then(|(_, active)| (!active.is_empty()).then(|| active.clone())),
            }
        })
        .collect();
    Ok(LogUnits { available: true, message: None, units: status })
}

/// One line of the journal of a unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    /// When it was written, as RFC 3339 in UTC.
    pub timestamp: String,
    /// What was written; a message longer than 4096 characters is cut and ends in `…`.
    pub message: String,
    /// How serious it is, as `syslog` numbers it: `0` a panic to `7` a debug line.
    pub priority: Option<u8>,
}

/// The journal of one unit of a server, the oldest line first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitLogs {
    /// The unit without `.service`, as the API names it.
    pub unit: String,
    /// The lines that were read.
    pub entries: Vec<JournalEntry>,
    /// Whether lines were left out because more than were asked for exist.
    pub truncated: bool,
}

/// The longest message that is read whole; a longer one is cut.
const MAX_MESSAGE_CHARS: usize = 4096;

/// The exit code of [`UNIT_LOGS_SCRIPT`] where the server has no `journalctl`.
const NO_JOURNALD: i32 = 3;

/// The script that reads the last `__LINES__` lines of the journal of
/// `__UNIT__`. The unit is one of [`LOG_UNITS`] with `.service`, never
/// anything a request gave. Its hints stay on: the one that says the journal
/// may not be read is how an empty answer is told from an empty journal.
const UNIT_LOGS_SCRIPT: &str = r#"
if ! command -v journalctl >/dev/null 2>&1; then
    echo "journald is not on this server: it logs nowhere this can read" >&2
    exit 3
fi
$SUDO journalctl --no-pager -o json -u '__UNIT__' -n __LINES__
"#;

/// Read the last `lines` lines of the journal of `unit` on the server of
/// `ctx`, the oldest first.
///
/// One line more than were asked for is read, so that the answer can say
/// lines were left out. A server without `journalctl`, or one whose journal
/// the user of Oxploy may not read, is refused with the reason.
#[instrument(skip_all, fields(local = ctx.is_local(), unit = unit.name, lines))]
#[allow(clippy::future_not_send)]
pub async fn unit_logs(
    ctx: &ServerContext,
    unit: &'static LogUnit,
    lines: usize,
) -> Result<UnitLogs, HostError> {
    let lines = lines.max(1);
    let script = UNIT_LOGS_SCRIPT
        .replace("__UNIT__", &format!("{}.service", unit.name))
        .replace("__LINES__", &(lines + 1).to_string());
    let output = exec(ctx, &script).await?;
    if output.exit_code == NO_JOURNALD {
        return Err(HostError::Refused(reason(&output)));
    }
    if output.exit_code != 0 {
        return Err(HostError::Failed(reason(&output)));
    }
    if output.stdout.trim().is_empty() && !output.stderr.trim().is_empty() {
        return Err(HostError::Refused(reason(&output)));
    }

    let mut entries: Vec<JournalEntry> = Vec::new();
    for line in output.stdout.lines().filter(|line| !line.trim().is_empty()) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let micros = value.get("__REALTIME_TIMESTAMP").and_then(|time| {
            time.as_str().and_then(|time| time.parse::<i64>().ok()).or_else(|| time.as_i64())
        });
        let timestamp = micros
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_micros)
            .map_or_else(String::new, |time| {
                time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            });
        let message = match value.get("MESSAGE") {
            Some(serde_json::Value::String(text)) => text.clone(),
            Some(serde_json::Value::Array(parts)) => parts
                .iter()
                .filter_map(|part| {
                    part.as_str()
                        .map(ToOwned::to_owned)
                        .or_else(|| part.as_u64().map(|_| "?".to_owned()))
                })
                .collect::<String>(),
            _ => String::new(),
        };
        entries.push(JournalEntry {
            timestamp,
            message: cut(&message, MAX_MESSAGE_CHARS),
            priority: value.get("PRIORITY").and_then(|priority| {
                priority
                    .as_str()
                    .and_then(|p| p.parse::<u8>().ok())
                    .or_else(|| priority.as_u64().and_then(|p| u8::try_from(p).ok()))
            }),
        });
    }
    let left_out = entries.len().saturating_sub(lines);
    if left_out > 0 {
        entries.drain(..left_out);
    }
    Ok(UnitLogs { unit: unit.name.to_owned(), entries, truncated: left_out > 0 })
}

/// A count the server gave as a number, read as a whole one that is never
/// negative.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
fn whole(value: f64) -> u64 {
    value.max(0.0).round() as u64
}

/// `text` cut to `max` characters, ending in `…` where something was cut.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut kept: String = text.chars().take(max.saturating_sub(1)).collect();
    kept.push('…');
    kept
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_unit_allow_list() {
        for name in ["docker", "containerd", "ssh", "sshd", "fail2ban", "cloud-init"] {
            assert!(log_unit(name).is_some(), "{name} must be readable");
        }
        assert_eq!(log_unit("docker.service").map(|unit| unit.name), Some("docker"));
        assert_eq!(log_unit(" docker ").map(|unit| unit.name), Some("docker"));
        for bad in ["auth", "", "systemd-journald", "docker.service.service", "../docker"] {
            assert!(log_unit(bad).is_none(), "{bad:?} must not be readable");
        }
        // Every allow-listed name resolves to itself.
        for unit in LOG_UNITS {
            assert_eq!(log_unit(unit.name).map(|found| found.name), Some(unit.name));
        }
    }
}
