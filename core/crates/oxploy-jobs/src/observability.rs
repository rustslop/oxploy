//! Application observability jobs (P23).
//!
//! The tick that checks uptime monitors, judges cron check-ins,
//! evaluates error alert rules, applies retention, and fires or
//! resolves alarms through P13 notifications.
//!
//! One pass ([`tick`]) does, per project settings row: delete data past
//! its retention window, run every HTTP monitor that is due and record
//! the check, mark cron monitors whose check-in is past due, and open or
//! close the matching alarm ([`fire_alarm`] / [`resolve_alarm`]), which
//! notifies through the persistent throttle of
//! [`oxploy_notifications`] keyed by the alarm. Error alert rules are
//! evaluated at ingest ([`evaluate_error_rules`], called by the Sentry
//! path) and again here, so a rule also fires when its window fills
//! without a fresh event in this pass.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration as StdDuration;

use futures::StreamExt as _;
use oxploy_infra::outbound;

use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};
use serde::Serialize;
use time::{Duration, OffsetDateTime};
use tracing::{instrument, warn};
use ulid::Ulid;

use oxploy_infra::db::entities::{
    alarm, analytics_event, cron_monitor, error_alert_rule, error_event, error_group,
    obs_request_log, obs_settings, otel_log, otel_metric, otel_span, session_replay, uptime_check,
    uptime_monitor,
};

use crate::{JobResult, notify_firing, notify_recovery};

/// How often the scheduler runs one observability pass.
pub const TICK_CRON: &str = "*/30 * * * * *";

/// How many uptime checks of one pass run at once.
pub const CHECK_CONCURRENCY: usize = 16;

/// How much earlier than its interval a monitor is taken, so that a tick that fires a
/// moment early does not put the check off by a whole tick.
const DUE_SLACK: Duration = Duration::seconds(2);

const REDIRECTS: usize = 5;

/// What one pass did, for logs and tests.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct TickReport {
    /// Monitors checked.
    pub checks_run: u16,
    /// Alarms opened in this pass.
    pub alarms_fired: u16,
    /// Alarms closed in this pass.
    pub alarms_resolved: u16,
    /// Rows deleted by retention.
    pub rows_retained_deleted: u64,
}

fn new_id() -> String {
    Ulid::new().to_string()
}

/// Whether an HTTP status answers a monitor: the expected status where
/// one is set, else any status below 400.
pub fn status_matches(expected: i32, actual: i32) -> bool {
    if expected > 0 { actual == expected } else { (200..400).contains(&actual) }
}

/// When a cron monitor's next check-in is due at the latest, and whether
/// `now` is past it: last check-in (or creation) plus the expected
/// interval plus the grace.
pub fn cron_is_late(
    last_checkin_at: Option<OffsetDateTime>,
    created_at: OffsetDateTime,
    expected_interval_secs: i64,
    grace_secs: i64,
    now: OffsetDateTime,
) -> bool {
    let base = last_checkin_at.unwrap_or(created_at);
    let deadline = base
        + Duration::seconds(expected_interval_secs.max(0))
        + Duration::seconds(grace_secs.max(0));
    now > deadline
}

/// Whether a monitor is due for a check at `now`.
pub fn monitor_due(
    last_checked_at: Option<OffsetDateTime>,
    interval_secs: i32,
    now: OffsetDateTime,
) -> bool {
    last_checked_at.is_none_or(|last| {
        now + DUE_SLACK >= last + Duration::seconds(i64::from(interval_secs.max(10)))
    })
}

fn alarm_message(
    name: &str,
    message: &str,
    severity: &str,
) -> oxploy_notifications::NotificationMessage {
    let sev = if severity.eq_ignore_ascii_case("error") {
        oxploy_notifications::Severity::Error
    } else if severity.eq_ignore_ascii_case("info") {
        oxploy_notifications::Severity::Info
    } else {
        oxploy_notifications::Severity::Warn
    };
    oxploy_notifications::NotificationMessage::new(name.to_owned(), message.to_owned())
        .severity(sev)
}

async fn notify_fired(
    db: &DatabaseConnection,
    project_id: &str,
    kind: &str,
    source_id: &str,
    name: &str,
    message: &str,
    severity: &str,
) {
    let key = oxploy_notifications::AlertKey::new(
        oxploy_notifications::NotificationEvent::ObservabilityAlarm,
        kind.to_owned(),
        source_id.to_owned(),
    );
    let _ = notify_firing(
        db,
        &key,
        alarm_message(name, message, severity).project(project_id),
        oxploy_notifications::ThrottlePolicy::once_until_recovery(),
    )
    .await;
}

async fn notify_resolved(
    db: &DatabaseConnection,
    project_id: &str,
    kind: &str,
    source_id: &str,
    name: &str,
) {
    let key = oxploy_notifications::AlertKey::new(
        oxploy_notifications::NotificationEvent::ObservabilityAlarm,
        kind.to_owned(),
        source_id.to_owned(),
    );
    let message = alarm_message(name, "resolved", "info").project(project_id);
    let _ = notify_recovery(db, &key, message).await;
}

/// Open (or refresh) the firing alarm for one source, unless it is
/// silenced. Returns the alarm row, or `None` while silenced.
pub async fn fire_alarm(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    kind: &str,
    source_id: &str,
    name: &str,
    severity: &str,
    message: &str,
) -> JobResult<Option<alarm::Model>> {
    let now = OffsetDateTime::now_utc();
    let existing = alarm::Entity::find()
        .filter(alarm::Column::SettingsId.eq(settings.id.clone()))
        .filter(alarm::Column::Kind.eq(kind.to_owned()))
        .filter(alarm::Column::SourceId.eq(source_id.to_owned()))
        .filter(alarm::Column::Status.is_in(["firing", "silenced"]))
        .order_by_desc(alarm::Column::FiredAt)
        .one(db)
        .await?;
    if let Some(row) = existing {
        if row.status == "silenced" && row.silenced_until.is_some_and(|until| until > now) {
            return Ok(None);
        }
        let mut active: alarm::ActiveModel = row.clone().into();
        active.status = Set("firing".to_owned());
        active.message = Set(message.to_owned());
        active.silenced_until = Set(None);
        active.updated_at = Set(now);
        let saved = active.update(db).await?;
        notify_fired(db, &settings.project_id, kind, source_id, name, message, severity).await;
        return Ok(Some(saved));
    }
    let row = alarm::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        kind: Set(kind.to_owned()),
        source_id: Set(source_id.to_owned()),
        name: Set(name.to_owned()),
        severity: Set(severity.to_owned()),
        status: Set("firing".to_owned()),
        message: Set(message.to_owned()),
        fired_at: Set(now),
        resolved_at: Set(None),
        silenced_until: Set(None),
        last_notified_at: Set(Some(now)),
        created_at: Set(now),
        updated_at: Set(now),
    };
    let saved = row.insert(db).await?;
    notify_fired(db, &settings.project_id, kind, source_id, name, message, severity).await;
    Ok(Some(saved))
}

/// Close the firing alarm for one source, if one is open, and tell the
/// channels it recovered. Returns whether one closed.
pub async fn resolve_alarm(
    db: &DatabaseConnection,
    settings_id: &str,
    kind: &str,
    source_id: &str,
) -> JobResult<bool> {
    let now = OffsetDateTime::now_utc();
    let Some(row) = alarm::Entity::find()
        .filter(alarm::Column::SettingsId.eq(settings_id.to_owned()))
        .filter(alarm::Column::Kind.eq(kind.to_owned()))
        .filter(alarm::Column::SourceId.eq(source_id.to_owned()))
        .filter(alarm::Column::Status.is_in(["firing", "silenced"]))
        .order_by_desc(alarm::Column::FiredAt)
        .one(db)
        .await?
    else {
        return Ok(false);
    };
    let name = row.name.clone();
    let project_id = row.project_id.clone();
    let mut active: alarm::ActiveModel = row.into();
    active.status = Set("resolved".to_owned());
    active.resolved_at = Set(Some(now));
    active.updated_at = Set(now);
    active.update(db).await?;
    notify_resolved(db, &project_id, kind, source_id, &name).await;
    Ok(true)
}

/// Evaluate the error alert rules of one settings row against one group,
/// firing each rule whose window count reached its threshold and whose
/// throttle has elapsed. Called at ingest and from the tick.
pub async fn evaluate_error_rules(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    group: &error_group::Model,
) -> JobResult<u16> {
    let now = OffsetDateTime::now_utc();
    let rules = error_alert_rule::Entity::find()
        .filter(error_alert_rule::Column::SettingsId.eq(settings.id.clone()))
        .filter(error_alert_rule::Column::Enabled.eq(true))
        .all(db)
        .await?;
    let mut fired = 0u16;
    for rule in rules {
        if rule.group_id.as_deref().is_some_and(|g| g != group.id) {
            continue;
        }
        let since = now - Duration::seconds(rule.window_secs.max(60));
        let count = error_event::Entity::find()
            .filter(error_event::Column::GroupId.eq(group.id.clone()))
            .filter(error_event::Column::ReceivedAt.gte(since))
            .count(db)
            .await?;
        if i64::try_from(count).unwrap_or(0) < rule.threshold_count.max(1) {
            continue;
        }
        let throttled = rule
            .last_fired_at
            .is_some_and(|last| now < last + Duration::seconds(rule.throttle_secs.max(0)));
        if throttled {
            continue;
        }
        let message = format!(
            "{} occurred {} times in {}s (group {})",
            group.title, count, rule.window_secs, group.id
        );
        if fire_alarm(db, settings, "error_rule", &rule.id, &rule.name, "error", &message)
            .await?
            .is_some()
        {
            fired += 1;
            let mut active: error_alert_rule::ActiveModel = rule.into();
            active.last_fired_at = Set(Some(now));
            active.update(db).await?;
        }
    }
    Ok(fired)
}

async fn run_http_check(
    monitor: &uptime_monitor::Model,
) -> (bool, Option<i32>, i32, Option<String>) {
    if let Err(why) = outbound::check_url(&monitor.url) {
        return (false, None, 0, Some(why.to_string()));
    }
    let timeout = StdDuration::from_secs(u64::try_from(monitor.timeout_secs.max(1)).unwrap_or(10));
    let client =
        match outbound::guarded_client(reqwest::Client::builder().timeout(timeout), REDIRECTS) {
            Ok(c) => c,
            Err(e) => return (false, None, 0, Some(e.to_string())),
        };
    let method = if monitor.method.eq_ignore_ascii_case("HEAD") {
        reqwest::Method::HEAD
    } else {
        reqwest::Method::GET
    };
    let started = std::time::Instant::now();
    match client.request(method, monitor.url.clone()).send().await {
        Ok(resp) => {
            let code = i32::from(resp.status().as_u16());
            let latency = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
            let ok = status_matches(monitor.expected_status, code);
            (ok, Some(code), latency, if ok { None } else { Some(format!("status {code}")) })
        }
        Err(e) => {
            let latency = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
            (false, None, latency, Some(oxploy_domain::observability::redact_text(&e.to_string())))
        }
    }
}

async fn retention_sweep(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
) -> JobResult<u64> {
    let now = OffsetDateTime::now_utc();
    let cutoff = now - Duration::days(i64::from(settings.retention_days.clamp(1, 3650)));
    let replay_cutoff =
        now - Duration::days(i64::from(settings.replay_retention_days.clamp(1, 3650)));
    let sid = settings.id.clone();
    let mut deleted = 0u64;
    deleted += otel_span::Entity::delete_many()
        .filter(otel_span::Column::SettingsId.eq(sid.clone()))
        .filter(otel_span::Column::IngestedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += otel_metric::Entity::delete_many()
        .filter(otel_metric::Column::SettingsId.eq(sid.clone()))
        .filter(otel_metric::Column::IngestedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += otel_log::Entity::delete_many()
        .filter(otel_log::Column::SettingsId.eq(sid.clone()))
        .filter(otel_log::Column::IngestedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += analytics_event::Entity::delete_many()
        .filter(analytics_event::Column::SettingsId.eq(sid.clone()))
        .filter(analytics_event::Column::CreatedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += session_replay::Entity::delete_many()
        .filter(session_replay::Column::SettingsId.eq(sid.clone()))
        .filter(session_replay::Column::CreatedAt.lt(replay_cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += uptime_check::Entity::delete_many()
        .filter(uptime_check::Column::SettingsId.eq(sid.clone()))
        .filter(uptime_check::Column::CheckedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    deleted += obs_request_log::Entity::delete_many()
        .filter(obs_request_log::Column::SettingsId.eq(sid.clone()))
        .filter(obs_request_log::Column::CreatedAt.lt(cutoff))
        .exec(db)
        .await?
        .rows_affected;
    Ok(deleted)
}

/// What one stored check changed.
struct Recorded {
    check: uptime_check::Model,
    fired: bool,
    resolved: bool,
}

/// Probe one monitor, store what was found as due at `stamp`, and open its alarm once it has
/// failed as many times in a row as its threshold, or resolve it when it answers.
async fn probe_and_record(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    monitor: &uptime_monitor::Model,
    stamp: OffsetDateTime,
) -> JobResult<Recorded> {
    let (ok, code, latency, error) = run_http_check(monitor).await;
    let checked_at = OffsetDateTime::now_utc();
    let check = uptime_check::ActiveModel {
        id: Set(new_id()),
        monitor_id: Set(monitor.id.clone()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        ok: Set(ok),
        status_code: Set(code),
        latency_ms: Set(latency),
        error: Set(error.clone()),
        checked_at: Set(checked_at),
    }
    .insert(db)
    .await?;
    let failures = if ok { 0 } else { monitor.consecutive_failures.saturating_add(1) };
    let mut active: uptime_monitor::ActiveModel = monitor.clone().into();
    active.last_checked_at = Set(Some(stamp));
    active.last_status_code = Set(code);
    active.last_latency_ms = Set(Some(latency));
    active.last_status = Set(Some(if ok { "up".to_owned() } else { "down".to_owned() }));
    active.consecutive_failures = Set(failures);
    active.updated_at = Set(checked_at);
    active.update(db).await?;
    let mut recorded = Recorded { check, fired: false, resolved: false };
    if ok {
        recorded.resolved =
            resolve_alarm(db, &settings.id, "uptime", &monitor.id).await.unwrap_or(false);
    } else if failures >= monitor.failure_threshold.max(1) {
        let message = format!(
            "{} ({}) is down: {}",
            monitor.name,
            monitor.url,
            error.as_deref().unwrap_or("check failed")
        );
        recorded.fired =
            fire_alarm(db, settings, "uptime", &monitor.id, &monitor.name, "error", &message)
                .await?
                .is_some();
    }
    Ok(recorded)
}

/// Run one check of one monitor now, store it, and open or resolve its
/// alarm. Used by the manual "check now" endpoint; the tick does the
/// same for every due monitor.
pub async fn check_monitor(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    monitor: &uptime_monitor::Model,
) -> JobResult<uptime_check::Model> {
    Ok(probe_and_record(db, settings, monitor, OffsetDateTime::now_utc()).await?.check)
}

/// The monitors a pass of this process is checking, so that a pass that starts while another
/// still waits for a slow target leaves that one alone.
static CHECKING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

struct Checking(String);

impl Checking {
    fn claim(monitor_id: &str) -> Option<Self> {
        let mut checking = CHECKING.lock().unwrap_or_else(PoisonError::into_inner);
        checking.insert(monitor_id.to_owned()).then(|| Self(monitor_id.to_owned()))
    }
}

impl Drop for Checking {
    fn drop(&mut self) {
        CHECKING.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.0);
    }
}

async fn check_due(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    monitor: uptime_monitor::Model,
    now: OffsetDateTime,
) -> Option<Recorded> {
    let _claim = Checking::claim(&monitor.id)?;
    let current = uptime_monitor::Entity::find_by_id(monitor.id.clone()).one(db).await;
    let current = match current {
        Ok(Some(current)) if current.last_checked_at == monitor.last_checked_at => current,
        Ok(_) => return None,
        Err(e) => {
            warn!(error = %e, monitor_id = %monitor.id, "uptime monitor not read");
            return None;
        }
    };
    match probe_and_record(db, settings, &current, now).await {
        Ok(recorded) => Some(recorded),
        Err(e) => {
            warn!(error = %e, monitor_id = %current.id, "uptime check not stored");
            None
        }
    }
}

/// One observability pass over every project that has settings.
///
/// It covers retention, late cron check-ins, error rules of recently active groups, and the due
/// uptime checks, at most [`CHECK_CONCURRENCY`] at a time.
#[instrument(skip(db))]
pub async fn tick(db: &DatabaseConnection) -> JobResult<TickReport> {
    let mut report = TickReport::default();
    let all = obs_settings::Entity::find().all(db).await?;
    let now = OffsetDateTime::now_utc();
    let mut due = Vec::new();
    for settings in &all {
        match retention_sweep(db, settings).await {
            Ok(n) => report.rows_retained_deleted += n,
            Err(e) => {
                warn!(error = %e, settings_id = %settings.id, "observability retention failed");
            }
        }
        judge_crons(db, settings, now, &mut report).await?;
        // Error rules for groups seen in the last hour.
        let since = now - Duration::hours(1);
        let recent = error_group::Entity::find()
            .filter(error_group::Column::SettingsId.eq(settings.id.clone()))
            .filter(error_group::Column::LastSeen.gte(since))
            .all(db)
            .await?;
        for group in &recent {
            match evaluate_error_rules(db, settings, group).await {
                Ok(n) => report.alarms_fired += n,
                Err(e) => warn!(error = %e, group_id = %group.id, "error rule evaluation failed"),
            }
        }
        let monitors = uptime_monitor::Entity::find()
            .filter(uptime_monitor::Column::SettingsId.eq(settings.id.clone()))
            .filter(uptime_monitor::Column::Enabled.eq(true))
            .all(db)
            .await?;
        due.extend(
            monitors
                .into_iter()
                .filter(|m| monitor_due(m.last_checked_at, m.interval_secs, now))
                .map(|monitor| (settings, monitor)),
        );
    }
    due.sort_by_key(|(_, monitor)| monitor.last_checked_at);
    let mut checks = Vec::with_capacity(due.len());
    for (settings, monitor) in due {
        checks.push(check_due(db, settings, monitor, now));
    }
    let checked: Vec<Option<Recorded>> =
        futures::stream::iter(checks).buffer_unordered(CHECK_CONCURRENCY).collect().await;
    for recorded in checked.into_iter().flatten() {
        report.checks_run += 1;
        report.alarms_fired += u16::from(recorded.fired);
        report.alarms_resolved += u16::from(recorded.resolved);
    }
    Ok(report)
}

async fn judge_crons(
    db: &DatabaseConnection,
    settings: &obs_settings::Model,
    now: OffsetDateTime,
    report: &mut TickReport,
) -> JobResult<()> {
    let crons = cron_monitor::Entity::find()
        .filter(cron_monitor::Column::SettingsId.eq(settings.id.clone()))
        .filter(cron_monitor::Column::Enabled.eq(true))
        .all(db)
        .await?;
    for cron in &crons {
        let late = cron_is_late(
            cron.last_checkin_at,
            cron.created_at,
            cron.expected_interval_secs,
            cron.grace_secs,
            now,
        );
        if late {
            if cron.last_status != "late" {
                let mut active: cron_monitor::ActiveModel = cron.clone().into();
                active.last_status = Set("late".to_owned());
                active.updated_at = Set(now);
                let _ = active.update(db).await;
            }
            let message = format!(
                "{} did not check in within {}s (grace {}s)",
                cron.name, cron.expected_interval_secs, cron.grace_secs
            );
            if fire_alarm(db, settings, "cron", &cron.id, &cron.name, &cron.severity, &message)
                .await?
                .is_some()
            {
                report.alarms_fired += 1;
            }
        } else if cron.last_status == "late"
            && resolve_alarm(db, &settings.id, "cron", &cron.id).await.unwrap_or(false)
        {
            report.alarms_resolved += 1;
            let mut active: cron_monitor::ActiveModel = cron.clone().into();
            active.last_status = Set("ok".to_owned());
            active.updated_at = Set(now);
            let _ = active.update(db).await;
        }
    }
    Ok(())
}

/// A map of monitor id to its last-24h uptime fraction, for status pages:
/// checks that answered divided by checks made. A monitor with no checks
/// in the window is absent from the map.
pub async fn uptime_fractions(
    db: &DatabaseConnection,
    monitor_ids: &[String],
) -> JobResult<BTreeMap<String, f64>> {
    let mut out = BTreeMap::new();
    if monitor_ids.is_empty() {
        return Ok(out);
    }
    let since = OffsetDateTime::now_utc() - Duration::days(1);
    let checks = uptime_check::Entity::find()
        .filter(uptime_check::Column::MonitorId.is_in(monitor_ids.to_vec()))
        .filter(uptime_check::Column::CheckedAt.gte(since))
        .all(db)
        .await?;
    let mut totals: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for check in checks {
        let entry = totals.entry(check.monitor_id.clone()).or_default();
        entry.1 += 1;
        if check.ok {
            entry.0 += 1;
        }
    }
    for (id, (ok, total)) in totals {
        if total > 0 {
            out.insert(
                id,
                f64::from(u32::try_from(ok).unwrap_or(u32::MAX))
                    / f64::from(u32::try_from(total).unwrap_or(u32::MAX)),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_matching() {
        assert!(status_matches(200, 200));
        assert!(!status_matches(200, 500));
        assert!(status_matches(0, 301));
        assert!(!status_matches(0, 404));
    }

    #[test]
    fn cron_lateness_uses_last_checkin_else_creation() {
        let created = OffsetDateTime::UNIX_EPOCH;
        assert!(!cron_is_late(None, created, 3600, 60, created + Duration::seconds(3600)));
        assert!(cron_is_late(None, created, 3600, 60, created + Duration::seconds(3661)));
        let checked = created + Duration::seconds(1000);
        assert!(cron_is_late(Some(checked), created, 3600, 60, created + Duration::seconds(5000)));
        assert!(!cron_is_late(Some(checked), created, 3600, 60, checked + Duration::seconds(3600)));
    }

    #[test]
    fn due_ness() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1000);
        assert!(monitor_due(None, 60, now));
        assert!(!monitor_due(Some(now - Duration::seconds(30)), 60, now));
        assert!(monitor_due(Some(now - Duration::seconds(61)), 60, now));
        assert!(monitor_due(Some(now - Duration::milliseconds(29_990)), 30, now));
        assert!(!monitor_due(Some(now - Duration::seconds(27)), 30, now));
    }
}
