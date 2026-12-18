//! Weekly notification digest aggregation, formatting, settings, and dispatch
//! (NTF-030; P13.S04).

use std::collections::BTreeMap;

use oxploy_infra::db::entities::{
    alert_history, backup_execution, deployment,
    enums::{DeploymentStatus, JobStatus},
    notification_digest_settings, server_health,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
    sea_query::OnConflict,
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tracing::instrument;
use utoipa::ToSchema;

use crate::alert_history::AlertHistoryState;
use crate::error::NotificationError;
use crate::fanout::{self, FanoutReport};
use crate::types::{NotificationEvent, NotificationMessage, Severity};

/// Singleton primary key for the instance-wide digest settings row.
pub const DIGEST_SETTINGS_ID: &str = "default";

/// Default 6-field cron schedule: Mondays at 08:00.
pub const DEFAULT_WEEKLY_DIGEST_CRON: &str = "0 0 8 * * Mon";

/// Persisted settings and last-delivery metadata for the weekly digest job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestSettings {
    /// Settings identifier (`"default"`).
    pub id: String,
    /// Whether the scheduled weekly digest job is enabled.
    pub enabled: bool,
    /// Normalized 6-field cron expression (`sec min hour dom month dow`).
    pub cron_expression: String,
    /// When the weekly digest was last dispatched.
    pub last_sent_at: Option<OffsetDateTime>,
    /// Start of the window covered by the last sent digest.
    pub last_window_start: Option<OffsetDateTime>,
    /// End of the window covered by the last sent digest.
    pub last_window_end: Option<OffsetDateTime>,
    /// Last modification timestamp.
    pub updated_at: OffsetDateTime,
}

impl From<notification_digest_settings::Model> for DigestSettings {
    fn from(row: notification_digest_settings::Model) -> Self {
        Self {
            id: row.id,
            enabled: row.enabled,
            cron_expression: row.cron_expression,
            last_sent_at: row.last_sent_at,
            last_window_start: row.last_window_start,
            last_window_end: row.last_window_end,
            updated_at: row.updated_at,
        }
    }
}

/// Deployment totals over the digest window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DigestDeploymentsSummary {
    /// Total deployments recorded in the window.
    pub total: usize,
    /// Deployments that finished with `done`.
    pub succeeded: usize,
    /// Deployments that finished with `error`.
    pub failed: usize,
    /// Deployments still running, cancelled, or without a terminal status.
    pub other: usize,
}

/// Backup execution totals over the digest window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DigestBackupsSummary {
    /// Total backup executions started in the window.
    pub total: usize,
    /// Backups that completed with `done`.
    pub succeeded: usize,
    /// Backups that ended with `failed`.
    pub failed: usize,
    /// Total uploaded backup size in bytes across the window.
    pub total_bytes: u64,
}

/// Alert history totals over the digest window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DigestAlertsSummary {
    /// Alerts opened during the window (excluding digest records themselves).
    pub opened: usize,
    /// Alerts automatically resolved during the window.
    pub resolved: usize,
    /// Alerts manually closed during the window.
    pub closed: usize,
    /// Total alerts still in `open` state as of the end of the window.
    pub currently_open: usize,
    /// Count of alerts opened in the window grouped by catalog event name.
    pub by_event: BTreeMap<String, usize>,
}

/// Snapshot of tracked server health.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DigestServersSummary {
    /// Total servers tracked in `server_health`.
    pub total: usize,
    /// Servers currently marked reachable.
    pub reachable: usize,
    /// Servers currently marked unreachable.
    pub unreachable: usize,
    /// Servers currently above their disk alert threshold.
    pub high_disk: usize,
}

/// Aggregated weekly digest across deployments, backups, alerts, and servers.
#[derive(Debug, Clone, PartialEq, Eq, ToSchema)]
pub struct WeeklyDigest {
    /// Inclusive start of the 7-day digest window.
    #[schema(value_type = String)]
    pub window_start: OffsetDateTime,
    /// Inclusive end of the 7-day digest window.
    #[schema(value_type = String)]
    pub window_end: OffsetDateTime,
    /// Deployment summary for the window.
    pub deployments: DigestDeploymentsSummary,
    /// Backup summary for the window.
    pub backups: DigestBackupsSummary,
    /// Alert history summary for the window.
    pub alerts: DigestAlertsSummary,
    /// Current server health summary.
    pub servers: DigestServersSummary,
}

/// Result of running one weekly digest dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestDispatchResult {
    /// The digest payload that was built (always populated when not skipped).
    pub digest: Option<WeeklyDigest>,
    /// Fan-out delivery report.
    pub report: FanoutReport,
    /// `true` when the job was skipped because weekly digests are disabled.
    pub skipped_disabled: bool,
}

/// Normalize (5-field -> 6-field) and validate a cron expression for the
/// weekly digest scheduler.
pub fn normalize_and_validate_cron(expression: &str) -> Result<String, NotificationError> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
        return Err(NotificationError::validation("cron_expression must not be empty"));
    }
    let fields: Vec<&str> = trimmed.split_whitespace().collect();
    let normalized = match fields.len() {
        5 => format!("0 {}", fields.join(" ")),
        6 | 7 => fields.join(" "),
        count => {
            return Err(NotificationError::validation(format!(
                "invalid cron_expression '{trimmed}': expected 5 or 6 whitespace-separated fields, found {count}"
            )));
        }
    };

    croner::parser::CronParser::builder()
        .seconds(croner::parser::Seconds::Required)
        .dom_and_dow(true)
        .build()
        .parse(&normalized)
        .map_err(|e| {
            NotificationError::validation(format!("invalid cron_expression '{trimmed}': {e}"))
        })?;

    Ok(normalized)
}

/// Read the weekly digest settings row, inserting the default enabled row if it
/// does not exist yet.
#[instrument(skip(db))]
pub async fn get_or_init_settings(
    db: &DatabaseConnection,
) -> Result<DigestSettings, NotificationError> {
    if let Some(row) = notification_digest_settings::Entity::find_by_id(DIGEST_SETTINGS_ID)
        .one(db)
        .await
        .map_err(|e| db_err(&e))?
    {
        return Ok(DigestSettings::from(row));
    }

    let now = OffsetDateTime::now_utc();
    let seed = notification_digest_settings::ActiveModel {
        id: Set(DIGEST_SETTINGS_ID.to_owned()),
        enabled: Set(true),
        cron_expression: Set(DEFAULT_WEEKLY_DIGEST_CRON.to_owned()),
        last_sent_at: Set(None),
        last_window_start: Set(None),
        last_window_end: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    };
    match notification_digest_settings::Entity::insert(seed)
        .on_conflict(
            OnConflict::column(notification_digest_settings::Column::Id).do_nothing().to_owned(),
        )
        .exec(db)
        .await
    {
        Ok(_) | Err(DbErr::RecordNotInserted) => {}
        Err(e) => return Err(db_err(&e)),
    }

    let row = notification_digest_settings::Entity::find_by_id(DIGEST_SETTINGS_ID)
        .one(db)
        .await
        .map_err(|e| db_err(&e))?
        .ok_or_else(|| NotificationError::database("weekly digest settings row missing"))?;
    Ok(DigestSettings::from(row))
}

/// Update weekly digest settings (`enabled` and/or `cron_expression`).
#[instrument(skip(db))]
pub async fn update_settings(
    db: &DatabaseConnection,
    enabled: Option<bool>,
    cron_expression: Option<&str>,
) -> Result<DigestSettings, NotificationError> {
    let _ = get_or_init_settings(db).await?;
    let existing = notification_digest_settings::Entity::find_by_id(DIGEST_SETTINGS_ID)
        .one(db)
        .await
        .map_err(|e| db_err(&e))?
        .ok_or_else(|| NotificationError::database("weekly digest settings row missing"))?;

    let validated_cron = cron_expression.map(normalize_and_validate_cron).transpose()?;
    let now = OffsetDateTime::now_utc();

    let mut active: notification_digest_settings::ActiveModel = existing.into();
    if let Some(flag) = enabled {
        active.enabled = Set(flag);
    }
    if let Some(expr) = validated_cron {
        active.cron_expression = Set(expr);
    }
    active.updated_at = Set(now);

    let updated = active.update(db).await.map_err(|e| db_err(&e))?;
    Ok(DigestSettings::from(updated))
}

/// Aggregate a weekly digest over `[window_start, window_end]` from Postgres.
#[instrument(skip(db))]
pub async fn build_weekly_digest(
    db: &DatabaseConnection,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
) -> Result<WeeklyDigest, NotificationError> {
    let deployments = collect_deployments_summary(db, window_start, window_end).await?;
    let backups = collect_backups_summary(db, window_start, window_end).await?;
    let alerts = collect_alerts_summary(db, window_start, window_end).await?;
    let servers = collect_servers_summary(db).await?;

    Ok(WeeklyDigest { window_start, window_end, deployments, backups, alerts, servers })
}

/// Build the notification message for a [`WeeklyDigest`].
#[must_use]
pub fn weekly_digest_message(digest: &WeeklyDigest) -> NotificationMessage {
    let start_str = fmt_ts(digest.window_start);
    let end_str = fmt_ts(digest.window_end);

    let has_issues = digest.alerts.currently_open > 0
        || digest.servers.unreachable > 0
        || digest.servers.high_disk > 0
        || digest.deployments.failed > 0
        || digest.backups.failed > 0;
    let severity = if has_issues { Severity::Warn } else { Severity::Info };

    let mut lines = vec![
        format!("Period: {start_str} to {end_str}"),
        format!(
            "Deployments: {} total ({} succeeded, {} failed)",
            digest.deployments.total, digest.deployments.succeeded, digest.deployments.failed
        ),
        format!(
            "Backups: {} total ({} succeeded, {} failed, {} bytes)",
            digest.backups.total,
            digest.backups.succeeded,
            digest.backups.failed,
            digest.backups.total_bytes
        ),
        format!(
            "Alerts: {} opened, {} resolved, {} closed, {} currently open",
            digest.alerts.opened,
            digest.alerts.resolved,
            digest.alerts.closed,
            digest.alerts.currently_open
        ),
        format!(
            "Servers: {} tracked ({} reachable, {} unreachable, {} high disk)",
            digest.servers.total,
            digest.servers.reachable,
            digest.servers.unreachable,
            digest.servers.high_disk
        ),
    ];

    if !digest.alerts.by_event.is_empty() {
        let breakdown: Vec<String> =
            digest.alerts.by_event.iter().map(|(ev, count)| format!("{ev}: {count}")).collect();
        lines.push(format!("Alerts by event: {}", breakdown.join(", ")));
    }

    NotificationMessage::new("Weekly Digest", lines.join("\n"))
        .severity(severity)
        .field("event", NotificationEvent::WeeklyDigest.as_str().to_owned())
        .field("window_start", start_str)
        .field("window_end", end_str)
        .field("deployments_total", digest.deployments.total.to_string())
        .field("deployments_failed", digest.deployments.failed.to_string())
        .field("backups_total", digest.backups.total.to_string())
        .field("backups_failed", digest.backups.failed.to_string())
        .field("alerts_opened", digest.alerts.opened.to_string())
        .field("alerts_currently_open", digest.alerts.currently_open.to_string())
        .field("servers_unreachable", digest.servers.unreachable.to_string())
}

/// Build and dispatch the weekly digest for the trailing 7 days at the current
/// UTC time. Skips when digests are disabled unless `force` is `true`.
#[instrument(skip(db))]
pub async fn send_weekly_digest(
    db: &DatabaseConnection,
    force: bool,
) -> Result<DigestDispatchResult, NotificationError> {
    send_weekly_digest_at(db, OffsetDateTime::now_utc(), force).await
}

/// Deterministic-clock variant of [`send_weekly_digest`].
#[instrument(skip(db))]
pub async fn send_weekly_digest_at(
    db: &DatabaseConnection,
    now: OffsetDateTime,
    force: bool,
) -> Result<DigestDispatchResult, NotificationError> {
    let settings = get_or_init_settings(db).await?;
    if !force && !settings.enabled {
        return Ok(DigestDispatchResult {
            digest: None,
            report: FanoutReport::default(),
            skipped_disabled: true,
        });
    }

    let window_end = now;
    let window_start = now - Duration::days(7);
    let digest = build_weekly_digest(db, window_start, window_end).await?;
    let message = weekly_digest_message(&digest);
    let report = fanout::dispatch_event(db, NotificationEvent::WeeklyDigest, &message).await?;

    if let Some(row) = notification_digest_settings::Entity::find_by_id(DIGEST_SETTINGS_ID)
        .one(db)
        .await
        .map_err(|e| db_err(&e))?
    {
        let mut active: notification_digest_settings::ActiveModel = row.into();
        active.last_sent_at = Set(Some(now));
        active.last_window_start = Set(Some(window_start));
        active.last_window_end = Set(Some(window_end));
        active.updated_at = Set(now);
        let _ = active.update(db).await.map_err(|e| db_err(&e))?;
    }

    Ok(DigestDispatchResult { digest: Some(digest), report, skipped_disabled: false })
}

async fn collect_deployments_summary(
    db: &DatabaseConnection,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
) -> Result<DigestDeploymentsSummary, NotificationError> {
    let rows = deployment::Entity::find().all(db).await.map_err(|e| db_err(&e))?;
    let mut summary = DigestDeploymentsSummary::default();
    for row in rows {
        let Ok(created_at) = OffsetDateTime::parse(&row.created_at, &Rfc3339) else {
            continue;
        };
        if created_at < window_start || created_at > window_end {
            continue;
        }
        summary.total += 1;
        match row.status {
            Some(DeploymentStatus::Done) => summary.succeeded += 1,
            Some(DeploymentStatus::Error) => summary.failed += 1,
            _ => summary.other += 1,
        }
    }
    Ok(summary)
}

async fn collect_backups_summary(
    db: &DatabaseConnection,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
) -> Result<DigestBackupsSummary, NotificationError> {
    let rows = backup_execution::Entity::find()
        .filter(backup_execution::Column::CreatedAt.gte(window_start))
        .filter(backup_execution::Column::CreatedAt.lte(window_end))
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let mut summary = DigestBackupsSummary::default();
    for row in rows {
        summary.total += 1;
        match row.status {
            JobStatus::Done => summary.succeeded += 1,
            JobStatus::Failed | JobStatus::Interrupted => summary.failed += 1,
            JobStatus::Queued
            | JobStatus::Running
            | JobStatus::CancelRequested
            | JobStatus::Cancelled => {}
        }
        if let Some(size) = row.size_bytes
            && let Ok(bytes) = u64::try_from(size)
        {
            summary.total_bytes = summary.total_bytes.saturating_add(bytes);
        }
    }
    Ok(summary)
}

async fn collect_alerts_summary(
    db: &DatabaseConnection,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
) -> Result<DigestAlertsSummary, NotificationError> {
    let digest_event = NotificationEvent::WeeklyDigest.as_str();
    let rows = alert_history::Entity::find()
        .filter(alert_history::Column::Event.ne(digest_event))
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let mut summary = DigestAlertsSummary::default();
    for row in rows {
        let state = AlertHistoryState::parse(&row.state).unwrap_or(AlertHistoryState::Open);
        if state == AlertHistoryState::Open {
            summary.currently_open += 1;
        }
        if row.opened_at >= window_start && row.opened_at <= window_end {
            summary.opened += 1;
            *summary.by_event.entry(row.event).or_insert(0) += 1;
        }
        if let Some(resolved_at) = row.resolved_at
            && resolved_at >= window_start
            && resolved_at <= window_end
        {
            match state {
                AlertHistoryState::Resolved => summary.resolved += 1,
                AlertHistoryState::Closed => summary.closed += 1,
                AlertHistoryState::Open => {}
            }
        }
    }
    Ok(summary)
}

async fn collect_servers_summary(
    db: &DatabaseConnection,
) -> Result<DigestServersSummary, NotificationError> {
    let rows = server_health::Entity::find().all(db).await.map_err(|e| db_err(&e))?;
    let mut summary = DigestServersSummary { total: rows.len(), ..Default::default() };
    for row in rows {
        if row.is_reachable {
            summary.reachable += 1;
        } else {
            summary.unreachable += 1;
        }
        if row.disk_alert_active {
            summary.high_disk += 1;
        }
    }
    Ok(summary)
}

fn fmt_ts(ts: OffsetDateTime) -> String {
    ts.format(&Rfc3339).unwrap_or_default()
}

fn db_err(err: &sea_orm::DbErr) -> NotificationError {
    NotificationError::database(format!("weekly digest database error: {err}"))
}
