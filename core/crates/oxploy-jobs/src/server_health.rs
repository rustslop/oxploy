//! Periodic server health checks: reachability, disk usage, state-change alerts,
//! and disk-threshold Docker cleanup triggering (SRV-013, SRV-014, SRV-018; P11.S05).
//!
//! Every [`TICK_CRON`] the scheduler runs [`ServerHealthMonitor::run_pass`].
//! Each active server (plus `"local"` for disk/Docker checks on the panel host)
//! gets deterministic per-server phase offsets within its reachability and disk
//! check intervals, plus a bounded sub-tick jitter delay when multiple servers
//! fall due in the same tick, so a fleet does not probe all hosts at once.
//!
//! Alerts fire on state transitions only:
//! - Reachability: after `unreachable_threshold` consecutive failed probes
//!   (default 2), the server is marked unreachable and one
//!   [`NotificationEvent::ServerUnreachable`] alert is sent. Subsequent failures
//!   back off and do not re-alert. When the server answers again, one recovery
//!   alert is sent with the outage duration.
//! - Disk usage: when usage reaches `disk_alert_threshold`, one
//!   [`NotificationEvent::HighDiskUsage`] alert is sent. It re-arms only after
//!   usage drops by [`DISK_RECOVERY_MARGIN`] percentage points below threshold.
//! - Disk-threshold cleanup: when `auto_cleanup_on_threshold` is enabled and
//!   usage reaches `docker_cleanup_threshold`, a `cleanup` job is queued (at
//!   most one in flight, with [`CLEANUP_COOLDOWN`] between automatic triggers).
//!
//! Maps to: `coolify/app/Jobs/ServerManagerJob.php`,
//!          `coolify/app/Jobs/ServerConnectionCheckJob.php`,
//!          `coolify/app/Jobs/ServerStorageCheckJob.php`

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use oxploy_infra::db::entities::enums::ServerStatus;
use oxploy_infra::db::entities::{server, server_health};
use oxploy_infra::db::services::core::{find_all_servers, find_server_by_id};
use oxploy_infra::process::{LocalExecutor, ProcessExecutor};
use oxploy_infra::server::{ServerContext, ServerExecutor, is_local_server_id};
use oxploy_infra::ssh::SshPool;
use oxploy_notifications::fanout::{
    high_disk_usage_message, server_recovered_message, server_unreachable_message,
    swarm_recovered_message, swarm_unhealthy_message,
};
use oxploy_notifications::{AlertKey, NotificationEvent, ThrottlePolicy};
use sea_orm::sea_query::{LockType, OnConflict};
use sea_orm::{
    ActiveModelTrait, DatabaseConnection, EntityTrait, QuerySelect, Set, TransactionTrait,
};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tracing::{debug, info, instrument, warn};

use crate::{JobError, JobResult, cleanup, notify_event, notify_firing, notify_recovery};

/// Cron cadence of the server health monitor tick (every 15 seconds).
pub const TICK_CRON: &str = "*/15 * * * * *";

/// Default consecutive failed reachability checks before marking unreachable.
pub const DEFAULT_UNREACHABLE_THRESHOLD: i32 = 2;

/// Valid range for `unreachable_threshold`.
pub const UNREACHABLE_THRESHOLD_RANGE: (i32, i32) = (1, 20);

/// Default reachability check interval in seconds.
pub const DEFAULT_REACHABILITY_INTERVAL_SECS: i32 = 60;

/// Default disk alert threshold percentage.
pub const DEFAULT_DISK_ALERT_THRESHOLD: i32 = 80;

/// Default disk check interval in seconds (5 minutes).
pub const DEFAULT_DISK_CHECK_INTERVAL_SECS: i32 = 300;

/// Default Docker cleanup disk threshold percentage.
pub const DEFAULT_DOCKER_CLEANUP_THRESHOLD: i32 = 80;

/// Valid range for percentage thresholds (disk alert and Docker cleanup).
pub const THRESHOLD_PERCENT_RANGE: (i32, i32) = (1, 100);

/// Valid range for reachability and disk check intervals in seconds.
pub const INTERVAL_SECS_RANGE: (i32, i32) = (15, 86_400);

/// Default mount path checked by `df -P`.
pub const DEFAULT_DISK_MOUNT: &str = "/";

/// Percentage points below `disk_alert_threshold` required to re-arm disk alerts.
pub const DISK_RECOVERY_MARGIN: u32 = 5;

/// Minimum wait between automatic disk-threshold cleanup triggers on one server.
pub const CLEANUP_COOLDOWN: Duration = Duration::from_mins(15);

/// Attempts per reachability check to absorb brief transient drops.
const SSH_ATTEMPTS: usize = 2;

/// Delay between attempts within a single reachability check.
const SSH_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Timeout for one SSH connect or command probe.
const SSH_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Timeout for the Docker daemon ping during a reachability check.
const DOCKER_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Timeout for the `df -P` disk check command.
const DISK_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum number of servers probed concurrently within one monitor pass.
const MAX_CONCURRENT_CHECKS: usize = 8;

/// Upper cap for unreachable backoff interval (1 hour).
const MAX_BACKOFF_SECS: i64 = 3_600;

/// Maximum sub-tick jitter spread when multiple servers are due in the same tick.
const MAX_SUB_TICK_JITTER_MS: u64 = 5_000;

/// Maximum stored length for reachability error text.
const ERROR_LIMIT: usize = 512;

/// Canonical `server_health.server_id`: `"local"` for the panel host, or the
/// remote server's id.
#[must_use]
pub fn canonical_server_id(server_id: Option<&str>) -> String {
    if is_local_server_id(server_id) {
        "local".to_owned()
    } else {
        server_id.unwrap_or_default().to_owned()
    }
}

/// Validate a mount point path for `df -P`.
///
/// Must be a non-empty absolute POSIX path up to 255 bytes containing only
/// safe path characters (`[A-Za-z0-9/_.-]`) and no `..` traversal segment.
///
/// # Errors
///
/// Returns a human-readable validation message if the mount path is invalid.
pub fn validate_disk_mount(mount: &str) -> Result<(), String> {
    if mount.is_empty() || mount.len() > 255 {
        return Err("disk_mount must be between 1 and 255 characters".to_owned());
    }
    if !mount.starts_with('/') {
        return Err("disk_mount must be an absolute path starting with '/'".to_owned());
    }
    if !mount.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.')) {
        return Err(
            "disk_mount may contain only ASCII letters, digits, '/', '_', '-', and '.'".to_owned()
        );
    }
    if mount.split('/').any(|seg| seg == "..") {
        return Err("disk_mount must not contain '..' segments".to_owned());
    }
    Ok(())
}

/// Deterministic 64-bit FNV-1a hash for stable per-server jitter offsets.
fn fnv1a_64(server_id: &str, salt: &str) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = OFFSET_BASIS;
    for byte in server_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash ^= 0xff;
    hash = hash.wrapping_mul(PRIME);
    for byte in salt.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Deterministic phase offset in `0..interval_secs` for `(server_id, salt)`.
///
/// Different servers (and reachability vs. disk checks on the same server)
/// land on different phase slots so fleet checks spread across the interval.
#[must_use]
pub fn stable_phase_secs(server_id: &str, salt: &str, interval_secs: i64) -> i64 {
    let interval = u64::try_from(interval_secs.max(1)).unwrap_or(1);
    let slot = fnv1a_64(server_id, salt) % interval;
    i64::try_from(slot).unwrap_or(0)
}

/// Most recent scheduled phase slot at or before `now_secs`.
#[must_use]
pub const fn last_scheduled_slot(now_secs: i64, interval_secs: i64, phase_secs: i64) -> i64 {
    let interval = if interval_secs < 1 { 1 } else { interval_secs };
    let phase = phase_secs.rem_euclid(interval);
    let cycle = (now_secs - phase).div_euclid(interval);
    cycle * interval + phase
}

/// Backoff multiplier for chronically unreachable servers.
///
/// Stays at `1x` up through `threshold` failures so outages are detected and
/// short recoveries are noticed immediately, then backs off to `2x`, `4x`, `8x`.
#[must_use]
pub const fn reachability_backoff_multiplier(unreachable_count: i32, threshold: i32) -> i64 {
    let t = if threshold < 1 { 1 } else { threshold };
    if unreachable_count <= t {
        1
    } else if unreachable_count <= t + 3 {
        2
    } else if unreachable_count <= t + 9 {
        4
    } else {
        8
    }
}

/// Effective reachability check interval in seconds after applying backoff.
#[must_use]
pub const fn effective_reachability_interval(
    base_secs: i32,
    unreachable_count: i32,
    threshold: i32,
) -> i64 {
    let base = if base_secs < 1 { 1 } else { base_secs as i64 };
    let mult = reachability_backoff_multiplier(unreachable_count, threshold);
    let scaled = base.saturating_mul(mult);
    let cap = if base > MAX_BACKOFF_SECS { base } else { MAX_BACKOFF_SECS };
    if scaled > cap { cap } else { scaled }
}

/// Whether a periodic check is due at `now_secs` given its last run timestamp
/// (or row creation time before the first check), interval, and phase offset.
#[must_use]
pub const fn is_check_due(
    now_secs: i64,
    last_checked_secs: Option<i64>,
    created_at_secs: i64,
    interval_secs: i64,
    phase_secs: i64,
) -> bool {
    let slot = last_scheduled_slot(now_secs, interval_secs, phase_secs);
    let baseline = match last_checked_secs {
        Some(ts) => ts,
        None => created_at_secs,
    };
    baseline < slot
}

/// Bounded sub-tick jitter delay in milliseconds when multiple servers fall due
/// in the same tick, preventing simultaneous SSH bursts.
#[must_use]
pub fn sub_tick_jitter_ms(
    server_id: &str,
    now_secs: i64,
    due_count: usize,
    interval_secs: i64,
) -> u64 {
    if due_count <= 1 {
        return 0;
    }
    let interval_u64 = u64::try_from(interval_secs.max(1)).unwrap_or(1);
    let window_ms = interval_u64.saturating_mul(250).min(MAX_SUB_TICK_JITTER_MS);
    if window_ms == 0 {
        return 0;
    }
    let bucket = (now_secs / 15).to_string();
    fnv1a_64(server_id, &bucket) % window_ms
}

/// Whether disk usage has dropped far enough below `threshold_percent` to
/// re-arm the high-disk alert.
#[must_use]
pub const fn disk_has_recovered(used_percent: u32, threshold_percent: u32) -> bool {
    let recover_at = if threshold_percent > DISK_RECOVERY_MARGIN {
        threshold_percent - DISK_RECOVERY_MARGIN
    } else {
        threshold_percent.saturating_sub(1)
    };
    used_percent <= recover_at
}

/// Parse the used-space percentage from POSIX `df -P <mount>` stdout.
///
/// Works on both GNU coreutils and BusyBox (Alpine).
#[must_use]
pub fn parse_df_percent(stdout: &str) -> Option<u32> {
    let mut lines = stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    let _header = lines.next()?;
    let data_line = lines.next_back()?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if let Some(pct) = cols.get(4).and_then(|tok| parse_percent_token(tok)) {
        return Some(pct);
    }
    // Fallback for filesystems with spaces in their source name: scan tokens
    // before the final mount column from right to left.
    let search_end = cols.len().saturating_sub(1);
    cols[..search_end].iter().rev().find_map(|tok| parse_percent_token(tok))
}

fn parse_percent_token(token: &str) -> Option<u32> {
    let raw = token.strip_suffix('%')?;
    let value = raw.parse::<u32>().ok()?;
    (value <= 100).then_some(value)
}

/// Format an outage duration in seconds for recovery notifications.
#[must_use]
pub fn format_down_for(secs: i64) -> String {
    let total = secs.max(0);
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let mins = (total % 3_600) / 60;
    let rem_secs = total % 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {rem_secs}s")
    } else {
        format!("{rem_secs}s")
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn truncate_error(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.len() <= ERROR_LIMIT {
        trimmed.to_owned()
    } else {
        let mut end = ERROR_LIMIT;
        while !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}...", &trimmed[..end])
    }
}

/// Read disk usage percentage for `mount` using a [`ServerContext`].
///
/// # Errors
///
/// Returns an error string if `mount` is invalid, the command times out or
/// fails, or `df -P` output cannot be parsed.
#[instrument(skip(ctx), fields(server_id = ?ctx.server_id(), mount))]
pub async fn read_disk_usage(ctx: &ServerContext, mount: &str) -> Result<u32, String> {
    read_disk_usage_on_executor(ctx.executor(), mount).await
}

/// Read disk usage percentage for `mount` using any [`ServerExecutor`].
///
/// # Errors
///
/// Returns an error string if `mount` is invalid, the command times out or
/// fails, or `df -P` output cannot be parsed.
pub async fn read_disk_usage_on_executor(
    executor: &ServerExecutor,
    mount: &str,
) -> Result<u32, String> {
    validate_disk_mount(mount)?;
    let cmd = format!("df -P {}", shell_quote(mount));
    let output = tokio::time::timeout(DISK_PROBE_TIMEOUT, executor.exec(&cmd))
        .await
        .map_err(|_| format!("df -P timed out after {}s", DISK_PROBE_TIMEOUT.as_secs()))?
        .map_err(|e| format!("failed to run df -P: {e}"))?;
    if !output.success() {
        let detail = output.stderr.trim();
        return Err(if detail.is_empty() {
            format!("df -P exited with status {}", output.exit_code)
        } else {
            format!("df -P exited with status {}: {detail}", output.exit_code)
        });
    }
    parse_df_percent(&output.stdout)
        .ok_or_else(|| format!("could not parse disk usage percentage from df output for {mount}"))
}

// ---------------------------------------------------------------------------
// Configuration & persistence helpers
// ---------------------------------------------------------------------------

/// Partial update to a server's health and disk-threshold settings.
#[derive(Debug, Default, Clone)]
pub struct ServerHealthConfigUpdate {
    /// Consecutive failed probes required before marking unreachable.
    pub unreachable_threshold: Option<i32>,
    /// Seconds between reachability checks.
    pub reachability_check_interval_secs: Option<i32>,
    /// Mount point checked for disk usage.
    pub disk_mount: Option<String>,
    /// Percentage at or above which a high-disk alert fires.
    pub disk_alert_threshold: Option<i32>,
    /// Seconds between disk checks.
    pub disk_check_interval_secs: Option<i32>,
    /// Percentage at or above which Docker cleanup runs.
    pub docker_cleanup_threshold: Option<i32>,
    /// Whether crossing `docker_cleanup_threshold` automatically queues cleanup.
    pub auto_cleanup_on_threshold: Option<bool>,
    /// Whether scheduled nightly cleanup runs even below `docker_cleanup_threshold`.
    pub force_docker_cleanup: Option<bool>,
    /// Whether automatic/scheduled cleanup also prunes unused volumes.
    pub delete_unused_volumes: Option<bool>,
    /// Whether automatic/scheduled cleanup also prunes unused networks.
    pub delete_unused_networks: Option<bool>,
}

impl ServerHealthConfigUpdate {
    /// Validate every supplied field, returning `(field_name, error_message)`
    /// for the first invalid field.
    ///
    /// # Errors
    ///
    /// Returns the field name and validation message when a value is out of range.
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        if let Some(v) = self.unreachable_threshold
            && !(UNREACHABLE_THRESHOLD_RANGE.0..=UNREACHABLE_THRESHOLD_RANGE.1).contains(&v)
        {
            return Err((
                "unreachable_threshold",
                format!(
                    "unreachable_threshold must be between {} and {}",
                    UNREACHABLE_THRESHOLD_RANGE.0, UNREACHABLE_THRESHOLD_RANGE.1
                ),
            ));
        }
        if let Some(v) = self.reachability_check_interval_secs
            && !(INTERVAL_SECS_RANGE.0..=INTERVAL_SECS_RANGE.1).contains(&v)
        {
            return Err((
                "reachability_check_interval_secs",
                format!(
                    "reachability_check_interval_secs must be between {} and {} seconds",
                    INTERVAL_SECS_RANGE.0, INTERVAL_SECS_RANGE.1
                ),
            ));
        }
        if let Some(ref mount) = self.disk_mount
            && let Err(msg) = validate_disk_mount(mount)
        {
            return Err(("disk_mount", msg));
        }
        if let Some(v) = self.disk_alert_threshold
            && !(THRESHOLD_PERCENT_RANGE.0..=THRESHOLD_PERCENT_RANGE.1).contains(&v)
        {
            return Err((
                "disk_alert_threshold",
                format!(
                    "disk_alert_threshold must be between {} and {}",
                    THRESHOLD_PERCENT_RANGE.0, THRESHOLD_PERCENT_RANGE.1
                ),
            ));
        }
        if let Some(v) = self.disk_check_interval_secs
            && !(INTERVAL_SECS_RANGE.0..=INTERVAL_SECS_RANGE.1).contains(&v)
        {
            return Err((
                "disk_check_interval_secs",
                format!(
                    "disk_check_interval_secs must be between {} and {} seconds",
                    INTERVAL_SECS_RANGE.0, INTERVAL_SECS_RANGE.1
                ),
            ));
        }
        if let Some(v) = self.docker_cleanup_threshold
            && !(THRESHOLD_PERCENT_RANGE.0..=THRESHOLD_PERCENT_RANGE.1).contains(&v)
        {
            return Err((
                "docker_cleanup_threshold",
                format!(
                    "docker_cleanup_threshold must be between {} and {}",
                    THRESHOLD_PERCENT_RANGE.0, THRESHOLD_PERCENT_RANGE.1
                ),
            ));
        }
        Ok(())
    }
}

/// Default in-memory `server_health::Model` for a server without a row yet.
#[must_use]
pub fn default_health_model(canonical_id: &str) -> server_health::Model {
    let now = OffsetDateTime::now_utc();
    server_health::Model {
        server_id: canonical_id.to_owned(),
        is_reachable: true,
        is_usable: true,
        unreachable_count: 0,
        unreachable_threshold: DEFAULT_UNREACHABLE_THRESHOLD,
        unreachable_since: None,
        unreachable_alert_sent: false,
        last_reachability_error: None,
        last_reachability_checked_at: None,
        reachability_check_interval_secs: DEFAULT_REACHABILITY_INTERVAL_SECS,
        disk_usage_percent: None,
        disk_mount: DEFAULT_DISK_MOUNT.to_owned(),
        disk_alert_threshold: DEFAULT_DISK_ALERT_THRESHOLD,
        disk_alert_active: false,
        last_disk_alert_at: None,
        last_disk_checked_at: None,
        disk_check_interval_secs: DEFAULT_DISK_CHECK_INTERVAL_SECS,
        docker_cleanup_threshold: DEFAULT_DOCKER_CLEANUP_THRESHOLD,
        auto_cleanup_on_threshold: true,
        force_docker_cleanup: false,
        delete_unused_volumes: false,
        delete_unused_networks: false,
        last_cleanup_triggered_at: None,
        created_at: now,
        updated_at: now,
    }
}

fn default_active_model(canonical_id: &str, now: OffsetDateTime) -> server_health::ActiveModel {
    server_health::ActiveModel {
        server_id: Set(canonical_id.to_owned()),
        is_reachable: Set(true),
        is_usable: Set(true),
        unreachable_count: Set(0),
        unreachable_threshold: Set(DEFAULT_UNREACHABLE_THRESHOLD),
        unreachable_since: Set(None),
        unreachable_alert_sent: Set(false),
        last_reachability_error: Set(None),
        last_reachability_checked_at: Set(None),
        reachability_check_interval_secs: Set(DEFAULT_REACHABILITY_INTERVAL_SECS),
        disk_usage_percent: Set(None),
        disk_mount: Set(DEFAULT_DISK_MOUNT.to_owned()),
        disk_alert_threshold: Set(DEFAULT_DISK_ALERT_THRESHOLD),
        disk_alert_active: Set(false),
        last_disk_alert_at: Set(None),
        last_disk_checked_at: Set(None),
        disk_check_interval_secs: Set(DEFAULT_DISK_CHECK_INTERVAL_SECS),
        docker_cleanup_threshold: Set(DEFAULT_DOCKER_CLEANUP_THRESHOLD),
        auto_cleanup_on_threshold: Set(true),
        force_docker_cleanup: Set(false),
        delete_unused_volumes: Set(false),
        delete_unused_networks: Set(false),
        last_cleanup_triggered_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
}

/// Ensure a `server_health` row exists for `canonical_id` and return it.
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] on database failure.
pub async fn ensure_health_row(
    db: &DatabaseConnection,
    canonical_id: &str,
) -> Result<server_health::Model, sea_orm::DbErr> {
    if let Some(existing) =
        server_health::Entity::find_by_id(canonical_id.to_owned()).one(db).await?
    {
        return Ok(existing);
    }
    let now = OffsetDateTime::now_utc();
    let active = default_active_model(canonical_id, now);
    match server_health::Entity::insert(active)
        .on_conflict(OnConflict::column(server_health::Column::ServerId).do_nothing().to_owned())
        .exec(db)
        .await
    {
        Ok(_) | Err(sea_orm::DbErr::RecordNotInserted) => {}
        Err(e) => return Err(e),
    }
    server_health::Entity::find_by_id(canonical_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| sea_orm::DbErr::RecordNotFound(format!("server_health {canonical_id}")))
}

/// Read the stored `server_health` row for `canonical_id`, or defaults when no
/// row exists yet (without writing to the database).
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db), fields(server_id = canonical_id))]
pub async fn get_health(
    db: &DatabaseConnection,
    canonical_id: &str,
) -> Result<server_health::Model, sea_orm::DbErr> {
    Ok(server_health::Entity::find_by_id(canonical_id.to_owned())
        .one(db)
        .await?
        .unwrap_or_else(|| default_health_model(canonical_id)))
}

/// Upsert configuration fields on `server_health` for `canonical_id`.
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db, update), fields(server_id = canonical_id))]
pub async fn update_health_config(
    db: &DatabaseConnection,
    canonical_id: &str,
    update: ServerHealthConfigUpdate,
) -> Result<server_health::Model, sea_orm::DbErr> {
    ensure_health_row(db, canonical_id).await?;
    let tx = db.begin().await?;
    let existing = server_health::Entity::find_by_id(canonical_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await?
        .ok_or_else(|| sea_orm::DbErr::RecordNotFound(format!("server_health {canonical_id}")))?;

    let threshold_changed = update
        .docker_cleanup_threshold
        .is_some_and(|new_t| new_t != existing.docker_cleanup_threshold);
    let mount_changed = update.disk_mount.as_deref().is_some_and(|m| m != existing.disk_mount);
    let new_alert_threshold = update.disk_alert_threshold.unwrap_or(existing.disk_alert_threshold);
    let current_disk = existing.disk_usage_percent;

    let mut active: server_health::ActiveModel = existing.into();
    if let Some(v) = update.unreachable_threshold {
        active.unreachable_threshold = Set(v);
    }
    if let Some(v) = update.reachability_check_interval_secs {
        active.reachability_check_interval_secs = Set(v);
    }
    if let Some(v) = update.disk_mount {
        active.disk_mount = Set(v);
    }
    if let Some(v) = update.disk_alert_threshold {
        active.disk_alert_threshold = Set(v);
    }
    if let Some(v) = update.disk_check_interval_secs {
        active.disk_check_interval_secs = Set(v);
    }
    if let Some(v) = update.docker_cleanup_threshold {
        active.docker_cleanup_threshold = Set(v);
    }
    if let Some(v) = update.auto_cleanup_on_threshold {
        active.auto_cleanup_on_threshold = Set(v);
    }
    if let Some(v) = update.force_docker_cleanup {
        active.force_docker_cleanup = Set(v);
    }
    if let Some(v) = update.delete_unused_volumes {
        active.delete_unused_volumes = Set(v);
    }
    if let Some(v) = update.delete_unused_networks {
        active.delete_unused_networks = Set(v);
    }
    if threshold_changed {
        active.last_cleanup_triggered_at = Set(None);
    }
    if mount_changed {
        active.disk_alert_active = Set(false);
    } else if let Some(used) = current_disk
        && let (Ok(u), Ok(t)) = (u32::try_from(used), u32::try_from(new_alert_threshold))
        && disk_has_recovered(u, t)
    {
        active.disk_alert_active = Set(false);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    let updated = active.update(&tx).await?;
    tx.commit().await?;
    Ok(updated)
}

/// Record a fresh post-cleanup disk usage reading on `server_health`, clearing
/// `disk_alert_active` if usage dropped past the recovery margin.
pub(crate) async fn record_post_cleanup_disk(
    db: &DatabaseConnection,
    canonical_id: &str,
    used_percent: u32,
) {
    let Ok(tx) = db.begin().await else {
        return;
    };
    let Ok(Some(existing)) = server_health::Entity::find_by_id(canonical_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await
    else {
        let _ = tx.rollback().await;
        return;
    };

    let now = OffsetDateTime::now_utc();
    let threshold = u32::try_from(existing.disk_alert_threshold).unwrap_or(80);
    let recovered = existing.disk_alert_active && disk_has_recovered(used_percent, threshold);
    let mut active: server_health::ActiveModel = existing.into();
    active.disk_usage_percent = Set(Some(i32::try_from(used_percent).unwrap_or(100)));
    active.last_disk_checked_at = Set(Some(now));
    if recovered {
        active.disk_alert_active = Set(false);
    }
    active.updated_at = Set(now);
    if active.update(&tx).await.is_ok() {
        let _ = tx.commit().await;
    }
}

// ---------------------------------------------------------------------------
// Monitor & check execution
// ---------------------------------------------------------------------------

/// Guard clearing the monitor's in-flight flag when a pass exits.
struct ReleaseOnDrop<'a>(&'a AtomicBool);

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Outcome of an on-demand or scheduled server health check.
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    /// Updated `server_health` row after the check.
    pub health: server_health::Model,
    /// `"unreachable"` or `"recovered"` when a reachability alert was emitted.
    pub reachability_alert_sent: Option<&'static str>,
    /// `true` when a high-disk alert was emitted during this check.
    pub disk_alert_sent: bool,
    /// Queued cleanup job ID when disk usage triggered automatic cleanup.
    pub cleanup_job_id: Option<String>,
}

/// Target server for a health check pass.
#[derive(Debug, Clone)]
struct CheckTarget {
    canonical_id: String,
    server_id: Option<String>,
    display_name: String,
}

enum ReachabilityAlert {
    Unreachable(String),
    Recovered(Option<String>),
}

/// Periodic server health monitor registered by [`crate::scheduler::JobScheduler`].
#[derive(Debug, Default)]
pub struct ServerHealthMonitor {
    running: AtomicBool,
}

impl ServerHealthMonitor {
    /// Create a new monitor instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Run one pass: inspect every eligible server, run reachability and disk
    /// checks for those whose staggered schedule is due, emit state-change
    /// alerts, and queue disk-threshold cleanups.
    #[instrument(skip_all)]
    pub async fn run_pass(&self, db: &DatabaseConnection) {
        if self.running.swap(true, Ordering::SeqCst) {
            warn!("server health monitor: previous pass still running, skipping");
            return;
        }
        let _guard = ReleaseOnDrop(&self.running);

        // Clean up any cleanup execution records orphaned by a killed worker.
        cleanup::fail_interrupted_executions(db).await;

        let targets = match load_eligible_targets(db).await {
            Ok(t) => t,
            Err(e) => {
                warn!(error = %e, "server health monitor: failed to load servers");
                return;
            }
        };

        let existing_rows: HashMap<String, server_health::Model> =
            match server_health::Entity::find().all(db).await {
                Ok(rows) => rows.into_iter().map(|r| (r.server_id.clone(), r)).collect(),
                Err(e) => {
                    warn!(error = %e, "server health monitor: failed to load server_health rows");
                    return;
                }
            };

        let now = OffsetDateTime::now_utc();
        let now_secs = now.unix_timestamp();

        let mut due_checks: Vec<(CheckTarget, bool, bool, i64)> = Vec::new();
        for target in targets {
            let row = if let Some(existing) = existing_rows.get(&target.canonical_id) {
                existing.clone()
            } else {
                match ensure_health_row(db, &target.canonical_id).await {
                    Ok(created) => created,
                    Err(e) => {
                        warn!(
                            server_id = %target.canonical_id,
                            error = %e,
                            "server health monitor: failed to initialize server_health row"
                        );
                        continue;
                    }
                }
            };

            let created_secs = row.created_at.unix_timestamp();

            let reach_interval = effective_reachability_interval(
                row.reachability_check_interval_secs,
                row.unreachable_count,
                row.unreachable_threshold,
            );
            let reach_phase =
                stable_phase_secs(&target.canonical_id, "reachability", reach_interval);
            let reach_due = is_check_due(
                now_secs,
                row.last_reachability_checked_at.map(OffsetDateTime::unix_timestamp),
                created_secs,
                reach_interval,
                reach_phase,
            );

            let disk_interval = i64::from(row.disk_check_interval_secs.max(1));
            let disk_phase = stable_phase_secs(&target.canonical_id, "disk", disk_interval);
            let disk_due = row.is_reachable
                && is_check_due(
                    now_secs,
                    row.last_disk_checked_at.map(OffsetDateTime::unix_timestamp),
                    created_secs,
                    disk_interval,
                    disk_phase,
                );

            if reach_due || disk_due {
                let min_interval = if reach_due && disk_due {
                    reach_interval.min(disk_interval)
                } else if reach_due {
                    reach_interval
                } else {
                    disk_interval
                };
                due_checks.push((target, reach_due, disk_due, min_interval));
            }
        }

        let due_count = due_checks.len();
        if due_count == 0 {
            return;
        }

        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_CHECKS));
        let mut join_set = JoinSet::new();

        for (target, run_reach, run_disk, min_interval) in due_checks {
            let db = db.clone();
            let sem = Arc::clone(&semaphore);
            let jitter_ms =
                sub_tick_jitter_ms(&target.canonical_id, now_secs, due_count, min_interval);

            join_set.spawn(async move {
                if jitter_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(jitter_ms)).await;
                }
                let Ok(_permit) = sem.acquire_owned().await else {
                    return;
                };
                if let Err(e) = run_checks_for_target(&db, &target, run_reach, run_disk).await {
                    warn!(
                        server_id = %target.canonical_id,
                        error = %e,
                        "server health check failed"
                    );
                }
            });
        }

        while let Some(res) = join_set.join_next().await {
            if let Err(e) = res {
                warn!(error = %e, "server health check task panicked or was cancelled");
            }
        }

        debug!(checked = due_count, "server health monitor pass completed");
    }
}

/// Run reachability and disk checks immediately for one server (`"local"` or
/// a remote server ID).
///
/// # Errors
///
/// Returns [`JobError::NotFound`] if a remote `server_id` does not exist, or
/// [`JobError::Database`] on database error.
#[instrument(skip(db), fields(server_id))]
pub async fn check_server_now(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> JobResult<CheckOutcome> {
    let target = if is_local_server_id(server_id) {
        CheckTarget {
            canonical_id: "local".to_owned(),
            server_id: None,
            display_name: "local".to_owned(),
        }
    } else {
        let id = server_id.unwrap_or_default();
        let row = find_server_by_id(db, id).await?.ok_or_else(|| JobError::NotFound {
            resource_type: "server".to_owned(),
            id: id.to_owned(),
        })?;
        let display_name = display_name_of(&row);
        CheckTarget {
            canonical_id: row.server_id.clone(),
            server_id: Some(row.server_id),
            display_name,
        }
    };

    run_checks_for_target(db, &target, true, true).await
}

fn display_name_of(row: &server::Model) -> String {
    let trimmed = row.name.trim();
    if trimmed.is_empty() { row.server_id.clone() } else { trimmed.to_owned() }
}

async fn load_eligible_targets(
    db: &DatabaseConnection,
) -> Result<Vec<CheckTarget>, sea_orm::DbErr> {
    let servers = find_all_servers(db).await?;
    let mut targets = Vec::with_capacity(servers.len() + 1);
    targets.push(CheckTarget {
        canonical_id: "local".to_owned(),
        server_id: None,
        display_name: "local".to_owned(),
    });

    for srv in servers {
        if srv.server_status != ServerStatus::Active {
            continue;
        }
        if srv.ip_address.trim().is_empty() {
            continue;
        }
        if matches!(srv.cloud_provision_status.as_deref(), Some("creating" | "provisioning")) {
            continue;
        }
        if oxploy_infra::server::transfer::transferred_away(db, &srv.server_id)
            .await
            .unwrap_or(false)
        {
            continue;
        }
        let display_name = display_name_of(&srv);
        targets.push(CheckTarget {
            canonical_id: srv.server_id.clone(),
            server_id: Some(srv.server_id),
            display_name,
        });
    }

    Ok(targets)
}

/// Probe SSH reachability of a remote server, retrying once after evicting any
/// stale pooled session to absorb transient network blips.
async fn probe_remote_server(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<ServerContext, String> {
    let mut last_err = String::new();
    for attempt in 1..=SSH_ATTEMPTS {
        if attempt > 1 {
            SshPool::global().evict(server_id).await;
            tokio::time::sleep(SSH_RETRY_DELAY).await;
        }
        let resolved =
            tokio::time::timeout(SSH_PROBE_TIMEOUT, ServerContext::resolve(db, Some(server_id)))
                .await;
        let ctx = match resolved {
            Ok(Ok(ctx)) => ctx,
            Ok(Err(e)) => {
                last_err = e.to_string();
                continue;
            }
            Err(_) => {
                last_err = format!("SSH connect timed out after {}s", SSH_PROBE_TIMEOUT.as_secs());
                continue;
            }
        };

        let probe =
            tokio::time::timeout(SSH_PROBE_TIMEOUT, ctx.executor().exec("ls / >/dev/null")).await;
        match probe {
            Ok(Ok(out)) if out.success() => return Ok(ctx),
            Ok(Ok(out)) => {
                let detail = out.stderr.trim();
                last_err = if detail.is_empty() {
                    format!("SSH probe exited with status {}", out.exit_code)
                } else {
                    format!("SSH probe exited with status {}: {detail}", out.exit_code)
                };
                ctx.close().await;
            }
            Ok(Err(e)) => {
                last_err = e.to_string();
                ctx.close().await;
            }
            Err(_) => {
                last_err = format!("SSH probe timed out after {}s", SSH_PROBE_TIMEOUT.as_secs());
                ctx.close().await;
            }
        }
    }

    SshPool::global().evict(server_id).await;
    Err(if last_err.is_empty() { "server did not answer SSH probe".to_owned() } else { last_err })
}

/// Ping the Docker daemon on an already-open [`ServerContext`].
async fn probe_docker_usable(ctx: &ServerContext) -> (bool, Option<String>) {
    match tokio::time::timeout(DOCKER_PROBE_TIMEOUT, ctx.docker().ping()).await {
        Ok(Ok(_)) => (true, None),
        Ok(Err(e)) => (false, Some(format!("Docker daemon did not answer: {e}"))),
        Err(_) => (
            false,
            Some(format!(
                "Docker daemon did not answer within {}s",
                DOCKER_PROBE_TIMEOUT.as_secs()
            )),
        ),
    }
}

async fn run_checks_for_target(
    db: &DatabaseConnection,
    target: &CheckTarget,
    run_reachability: bool,
    run_disk: bool,
) -> JobResult<CheckOutcome> {
    let mut current_row = ensure_health_row(db, &target.canonical_id).await?;
    let mut open_ctx: Option<ServerContext> = None;
    let mut reachability_alert_sent: Option<&'static str> = None;

    if run_reachability {
        if let Some(remote_id) = target.server_id.as_deref() {
            match probe_remote_server(db, remote_id).await {
                Ok(ctx) => {
                    let (usable, docker_err) = probe_docker_usable(&ctx).await;
                    let (updated, alert) =
                        persist_reachability_success(db, &target.canonical_id, usable, docker_err)
                            .await?;
                    current_row = updated;
                    if let Some(ReachabilityAlert::Recovered(down_for)) = alert {
                        info!(
                            server_id = %target.canonical_id,
                            server_name = %target.display_name,
                            down_for = ?down_for,
                            "server recovered and answers again; emitting recovery alert"
                        );
                        notify_event(
                            db,
                            NotificationEvent::ServerUnreachable,
                            server_recovered_message(&target.display_name, down_for.as_deref())
                                .server(&target.canonical_id),
                        )
                        .await;
                        reachability_alert_sent = Some("recovered");
                    }
                    open_ctx = Some(ctx);
                }
                Err(reason) => {
                    let (updated, alert) =
                        persist_reachability_failure(db, &target.canonical_id, &reason).await?;
                    current_row = updated;
                    if let Some(ReachabilityAlert::Unreachable(alert_reason)) = alert {
                        warn!(
                            server_id = %target.canonical_id,
                            server_name = %target.display_name,
                            reason = %alert_reason,
                            "server marked unreachable; emitting alert"
                        );
                        notify_event(
                            db,
                            NotificationEvent::ServerUnreachable,
                            server_unreachable_message(&target.display_name, &alert_reason),
                        )
                        .await;
                        reachability_alert_sent = Some("unreachable");
                    }
                }
            }
        } else {
            let (usable, docker_err) = match ServerContext::resolve(db, None).await {
                Ok(ctx) => {
                    let result = probe_docker_usable(&ctx).await;
                    open_ctx = Some(ctx);
                    result
                }
                Err(e) => (false, Some(format!("local Docker connection failed: {e}"))),
            };
            let (updated, _) =
                persist_reachability_success(db, &target.canonical_id, usable, docker_err).await?;
            current_row = updated;
        }
    }

    if run_reachability
        && current_row.is_reachable
        && current_row.is_usable
        && let Some(ref ctx) = open_ctx
    {
        check_swarm_health(db, ctx, target).await;
    }

    let mut disk_alert_sent = false;
    let mut cleanup_job_id: Option<String> = None;

    if run_disk && current_row.is_reachable {
        let mount = current_row.disk_mount.clone();
        let disk_reading = if target.server_id.is_none() {
            let local_exec = ServerExecutor::Local(LocalExecutor::new());
            read_disk_usage_on_executor(&local_exec, &mount).await
        } else if let Some(ref ctx) = open_ctx {
            read_disk_usage(ctx, &mount).await
        } else {
            match tokio::time::timeout(
                SSH_PROBE_TIMEOUT,
                ServerContext::resolve(db, target.server_id.as_deref()),
            )
            .await
            {
                Ok(Ok(ctx)) => {
                    let reading = read_disk_usage(&ctx, &mount).await;
                    open_ctx = Some(ctx);
                    reading
                }
                Ok(Err(e)) => Err(format!("could not connect for disk check: {e}")),
                Err(_) => Err(format!(
                    "SSH connect for disk check timed out after {}s",
                    SSH_PROBE_TIMEOUT.as_secs()
                )),
            }
        };

        if let Some(ctx) = open_ctx.take() {
            ctx.close().await;
        }

        match disk_reading {
            Ok(used_percent) => {
                let outcome = evaluate_disk_reading(db, target, &mount, used_percent).await?;
                current_row = outcome.row;
                disk_alert_sent = outcome.disk_alert_sent;
                cleanup_job_id = outcome.cleanup_job_id;
            }
            Err(reason) => {
                warn!(
                    server_id = %target.canonical_id,
                    mount = %mount,
                    error = %reason,
                    "disk usage check failed"
                );
            }
        }
    } else if let Some(ctx) = open_ctx.take() {
        ctx.close().await;
    }

    Ok(CheckOutcome {
        health: current_row,
        reachability_alert_sent,
        disk_alert_sent,
        cleanup_job_id,
    })
}

/// Inspect Docker Swarm cluster health on a reachable Swarm manager (NTF-028).
///
/// Standalone hosts (`LocalNodeState::INACTIVE`) and non-manager workers are
/// skipped. Emits throttled [`NotificationEvent::SwarmUnhealthy`] alerts when
/// the local Swarm node is in error/locked state, any cluster node is not ready
/// or unreachable as a manager, or any replicated service has fewer running
/// tasks than desired replicas, and emits one recovery when healthy again.
async fn check_swarm_health(db: &DatabaseConnection, ctx: &ServerContext, target: &CheckTarget) {
    use bollard::models::{LocalNodeState, NodeState, Reachability, TaskState};

    let Ok(Ok(info)) =
        tokio::time::timeout(DOCKER_PROBE_TIMEOUT, ctx.docker().inspect_system()).await
    else {
        return;
    };
    let Some(swarm) = info.swarm.as_ref() else {
        return;
    };

    let key = AlertKey::server(NotificationEvent::SwarmUnhealthy, &target.canonical_id);
    match swarm.local_node_state {
        Some(state @ (LocalNodeState::ERROR | LocalNodeState::LOCKED)) => {
            let detail = format!("local Swarm node state is {state}");
            notify_firing(
                db,
                &key,
                swarm_unhealthy_message(&target.display_name, &detail, Some(1), None)
                    .server(&target.canonical_id),
                ThrottlePolicy::default(),
            )
            .await;
            return;
        }
        Some(LocalNodeState::ACTIVE) if swarm.control_available == Some(true) => {}
        _ => return,
    }

    let Ok(Ok(nodes)) = tokio::time::timeout(DOCKER_PROBE_TIMEOUT, ctx.docker().list_nodes()).await
    else {
        return;
    };
    let Ok(Ok(services)) =
        tokio::time::timeout(DOCKER_PROBE_TIMEOUT, ctx.docker().list_services(None)).await
    else {
        return;
    };
    let Ok(Ok(tasks)) =
        tokio::time::timeout(DOCKER_PROBE_TIMEOUT, ctx.docker().list_tasks(None)).await
    else {
        return;
    };

    let mut unhealthy_nodes = 0usize;
    for node in &nodes {
        let state_bad = node.status.as_ref().and_then(|s| s.state) != Some(NodeState::READY);
        let manager_unreachable = node.manager_status.as_ref().and_then(|m| m.reachability)
            == Some(Reachability::UNREACHABLE);
        if state_bad || manager_unreachable {
            unhealthy_nodes += 1;
        }
    }

    let mut running_by_service: HashMap<&str, usize> = HashMap::new();
    for task in &tasks {
        if task.desired_state == Some(TaskState::RUNNING)
            && task.status.as_ref().and_then(|s| s.state) == Some(TaskState::RUNNING)
            && let Some(service_id) = task.service_id.as_deref()
        {
            *running_by_service.entry(service_id).or_insert(0) += 1;
        }
    }

    let mut unhealthy_services = 0usize;
    for svc in &services {
        let desired = svc
            .spec
            .as_ref()
            .and_then(|s| s.mode.as_ref())
            .and_then(|m| m.replicated.as_ref())
            .and_then(|r| r.replicas)
            .unwrap_or(0);
        if desired <= 0 {
            continue;
        }
        let running =
            svc.id.as_deref().and_then(|id| running_by_service.get(id).copied()).unwrap_or(0);
        if usize::try_from(desired).is_ok_and(|want| running < want) {
            unhealthy_services += 1;
        }
    }

    if unhealthy_nodes > 0 || unhealthy_services > 0 {
        let mut reasons = Vec::new();
        if unhealthy_nodes > 0 {
            reasons.push(format!("{unhealthy_nodes} node(s) unhealthy"));
        }
        if unhealthy_services > 0 {
            reasons.push(format!("{unhealthy_services} service(s) below desired replicas"));
        }
        let detail = reasons.join(", ");
        notify_firing(
            db,
            &key,
            swarm_unhealthy_message(
                &target.display_name,
                &detail,
                Some(unhealthy_nodes),
                Some(unhealthy_services),
            )
            .server(&target.canonical_id),
            ThrottlePolicy::default(),
        )
        .await;
    } else {
        notify_recovery(
            db,
            &key,
            swarm_recovered_message(&target.display_name).server(&target.canonical_id),
        )
        .await;
    }
}

async fn persist_reachability_success(
    db: &DatabaseConnection,
    canonical_id: &str,
    usable: bool,
    docker_err: Option<String>,
) -> Result<(server_health::Model, Option<ReachabilityAlert>), sea_orm::DbErr> {
    let tx = db.begin().await?;
    let existing = server_health::Entity::find_by_id(canonical_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await?
        .ok_or_else(|| sea_orm::DbErr::RecordNotFound(format!("server_health {canonical_id}")))?;

    let now = OffsetDateTime::now_utc();
    let alert = if existing.unreachable_alert_sent {
        let down_for =
            existing.unreachable_since.map(|since| format_down_for((now - since).whole_seconds()));
        Some(ReachabilityAlert::Recovered(down_for))
    } else {
        None
    };

    let mut active: server_health::ActiveModel = existing.into();
    active.is_reachable = Set(true);
    active.is_usable = Set(usable);
    active.unreachable_count = Set(0);
    active.unreachable_since = Set(None);
    active.unreachable_alert_sent = Set(false);
    active.last_reachability_error = Set(docker_err.map(|e| truncate_error(&e)));
    active.last_reachability_checked_at = Set(Some(now));
    active.updated_at = Set(now);

    let updated = active.update(&tx).await?;
    tx.commit().await?;
    Ok((updated, alert))
}

async fn persist_reachability_failure(
    db: &DatabaseConnection,
    canonical_id: &str,
    reason: &str,
) -> Result<(server_health::Model, Option<ReachabilityAlert>), sea_orm::DbErr> {
    let tx = db.begin().await?;
    let existing = server_health::Entity::find_by_id(canonical_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await?
        .ok_or_else(|| sea_orm::DbErr::RecordNotFound(format!("server_health {canonical_id}")))?;

    let now = OffsetDateTime::now_utc();
    let new_count = existing.unreachable_count.saturating_add(1);
    let threshold = existing.unreachable_threshold.max(1);
    let crossed = new_count >= threshold;
    let err_text = truncate_error(reason);

    let alert = if crossed && !existing.unreachable_alert_sent {
        Some(ReachabilityAlert::Unreachable(err_text.clone()))
    } else {
        None
    };

    let unreachable_since = if crossed {
        Some(existing.unreachable_since.unwrap_or(now))
    } else {
        existing.unreachable_since
    };
    let alert_sent = existing.unreachable_alert_sent || alert.is_some();

    let mut active: server_health::ActiveModel = existing.into();
    active.unreachable_count = Set(new_count);
    active.last_reachability_error = Set(Some(err_text));
    active.last_reachability_checked_at = Set(Some(now));
    if crossed {
        active.is_reachable = Set(false);
        active.is_usable = Set(false);
        active.unreachable_since = Set(unreachable_since);
        active.unreachable_alert_sent = Set(alert_sent);
    }
    active.updated_at = Set(now);

    let updated = active.update(&tx).await?;
    tx.commit().await?;
    Ok((updated, alert))
}

struct DiskEvalOutcome {
    row: server_health::Model,
    disk_alert_sent: bool,
    cleanup_job_id: Option<String>,
}

async fn evaluate_disk_reading(
    db: &DatabaseConnection,
    target: &CheckTarget,
    mount: &str,
    used_percent: u32,
) -> JobResult<DiskEvalOutcome> {
    let in_flight = cleanup::cleanup_in_flight(db, &target.canonical_id).await;
    let cooldown =
        time::Duration::seconds(i64::try_from(CLEANUP_COOLDOWN.as_secs()).unwrap_or(15 * 60));

    let tx = db.begin().await?;
    let existing = server_health::Entity::find_by_id(target.canonical_id.clone())
        .lock(LockType::Update)
        .one(&tx)
        .await?
        .ok_or_else(|| {
            sea_orm::DbErr::RecordNotFound(format!("server_health {}", target.canonical_id))
        })?;

    let now = OffsetDateTime::now_utc();
    let used_i32 = i32::try_from(used_percent).unwrap_or(100);

    let should_enqueue_cleanup = !in_flight
        && existing.auto_cleanup_on_threshold
        && used_i32 >= existing.docker_cleanup_threshold
        && existing.last_cleanup_triggered_at.is_none_or(|prev| (now - prev) >= cooldown);

    let alert_threshold = u32::try_from(existing.disk_alert_threshold).unwrap_or(80);
    let mut should_alert_disk = false;
    let mut new_disk_alert_active = existing.disk_alert_active;
    let mut new_last_disk_alert_at = existing.last_disk_alert_at;

    if used_percent >= alert_threshold {
        if !existing.disk_alert_active {
            should_alert_disk = true;
            new_disk_alert_active = true;
            new_last_disk_alert_at = Some(now);
        }
    } else if existing.disk_alert_active && disk_has_recovered(used_percent, alert_threshold) {
        new_disk_alert_active = false;
    }

    let mut active: server_health::ActiveModel = existing.into();
    active.disk_usage_percent = Set(Some(used_i32));
    active.last_disk_checked_at = Set(Some(now));
    active.disk_alert_active = Set(new_disk_alert_active);
    active.last_disk_alert_at = Set(new_last_disk_alert_at);
    if should_enqueue_cleanup {
        active.last_cleanup_triggered_at = Set(Some(now));
    }
    active.updated_at = Set(now);

    let updated = active.update(&tx).await?;
    tx.commit().await?;

    let mut cleanup_job_id = None;
    if should_enqueue_cleanup {
        match cleanup::enqueue_threshold_cleanup(db, &target.canonical_id).await {
            Ok(job_id) => {
                info!(
                    server_id = %target.canonical_id,
                    job_id = %job_id,
                    used_percent,
                    threshold = updated.docker_cleanup_threshold,
                    "disk usage exceeded cleanup threshold; queued Docker cleanup"
                );
                cleanup_job_id = Some(job_id);
            }
            Err(e) => {
                warn!(
                    server_id = %target.canonical_id,
                    error = %e,
                    "failed to enqueue threshold-triggered Docker cleanup"
                );
            }
        }
    }

    if should_alert_disk {
        warn!(
            server_id = %target.canonical_id,
            server_name = %target.display_name,
            mount,
            used_percent,
            threshold = alert_threshold,
            cleanup_queued = cleanup_job_id.is_some(),
            "server disk usage exceeded threshold; emitting alert"
        );
        notify_event(
            db,
            NotificationEvent::HighDiskUsage,
            high_disk_usage_message(
                &target.display_name,
                mount,
                used_percent,
                alert_threshold,
                cleanup_job_id.is_some(),
            )
            .server(&target.canonical_id),
        )
        .await;
    }

    Ok(DiskEvalOutcome { row: updated, disk_alert_sent: should_alert_disk, cleanup_job_id })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_df_percent_reads_gnu_and_busybox_output() {
        let gnu = "Filesystem      1K-blocks     Used Available Use% Mounted on\n/dev/sda1        10000000  5000000   5000000  50% /\n";
        assert_eq!(parse_df_percent(gnu), Some(50));
        let busybox = "Filesystem           1K-blocks      Used Available Use% Mounted on\n/dev/root              1000000    880000   120000  88% /\n";
        assert_eq!(parse_df_percent(busybox), Some(88));
        assert_eq!(parse_df_percent(""), None);
        assert_eq!(parse_df_percent("Filesystem 1K-blocks\n"), None);
    }

    #[test]
    fn disk_recovery_uses_the_margin() {
        assert!(disk_has_recovered(85, 90));
        assert!(!disk_has_recovered(86, 90));
        assert!(disk_has_recovered(4, 5));
        assert!(!disk_has_recovered(5, 5));
    }

    #[test]
    fn phase_and_backoff_are_bounded_and_stable() {
        let a = stable_phase_secs("srv-1", "reachability", 300);
        let b = stable_phase_secs("srv-1", "reachability", 300);
        assert_eq!(a, b);
        assert!((0..300).contains(&a));
        assert_eq!(reachability_backoff_multiplier(1, 3), 1);
        assert_eq!(reachability_backoff_multiplier(3, 3), 1);
        assert_eq!(reachability_backoff_multiplier(4, 3), 2);
        assert_eq!(reachability_backoff_multiplier(7, 3), 4);
        assert_eq!(reachability_backoff_multiplier(20, 3), 8);
        assert!(effective_reachability_interval(60, 20, 3) <= 3600);
        assert_eq!(format_down_for(0), "0s");
        assert_eq!(format_down_for(90), "1m 30s");
        assert_eq!(format_down_for(3661), "1h 1m");
        assert_eq!(canonical_server_id(None), "local");
        assert_eq!(canonical_server_id(Some("local")), "local");
        assert_eq!(canonical_server_id(Some("srv-9")), "srv-9");
        assert!(validate_disk_mount("/").is_ok());
        assert!(validate_disk_mount("/var/lib/docker").is_ok());
        assert!(validate_disk_mount("relative").is_err());
        assert!(validate_disk_mount("/a/../b").is_err());
        assert!(validate_disk_mount("/a b").is_err());
    }
}
