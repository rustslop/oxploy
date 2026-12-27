//! Backup safety net (P08.S04: BAK-014, BAK-015):
//!
//! 1. **Destination usability and hourly revalidation (BAK-015):** when an S3
//!    destination fails a backup upload or connectivity test, it is marked
//!    unusable (`is_usable = false`, `unusable_since`, `last_error`) and raises
//!    one [`NotificationEvent::BackupFailed`] alert (`alert_sent_at` suppresses
//!    duplicate alerts while the outage lasts). An hourly job re-tests every
//!    unusable destination within a bounded time budget; once a test or upload
//!    succeeds again, the destination is marked usable and its error / alert
//!    state is cleared.
//! 2. **Missed backup detection (BAK-014):** an hourly job checks every enabled
//!    scheduled `backup` and `volume_backup`. When a schedule has no successful
//!    run within 1.5 times its cron interval, it raises one
//!    [`NotificationEvent::BackupFailed`] alert via
//!    [`oxploy_notifications::fanout::backup_missing_message`]; a subsequent
//!    successful backup clears `missing_alert_sent_at` so a future miss alerts
//!    again.

use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};
use oxploy_infra::db::entities::enums::JobStatus;
use oxploy_infra::db::entities::{
    backup, backup_execution, cron_entry, destination, volume_backup,
};
use oxploy_infra::s3::S3Service;
use oxploy_notifications::NotificationEvent;
use oxploy_notifications::fanout::{backup_missing_message, destination_unusable_message};
use sea_orm::sea_query::{Expr, LockType};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, TransactionTrait,
};
use time::OffsetDateTime;
use tracing::{debug, info, instrument, warn};

/// Hourly schedule for checking missed database and volume backups (BAK-014).
pub const MISSING_BACKUP_CHECK_CRON: &str = "0 15 * * * *";

/// Hourly schedule for re-testing unusable S3 destinations (BAK-015).
pub const DESTINATION_REVALIDATE_CRON: &str = "0 5 * * * *";

/// Per-destination timeout when re-testing an unusable S3 endpoint so a
/// blackholed host does not stall the rest of the hourly pass.
const REVALIDATE_PER_DEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Total wall-clock budget for one hourly revalidation pass (20 minutes,
/// matching Coolify's `RevalidateUnusableS3StoragesJob::TIME_BUDGET_SECONDS`).
const REVALIDATE_TIME_BUDGET: Duration = Duration::from_mins(20);

/// Summary of one hourly revalidation pass over unusable S3 destinations.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RevalidationReport {
    /// Unusable destinations tested in this pass.
    pub checked: usize,
    /// Destinations that answered again and were marked usable.
    pub recovered: usize,
    /// Destinations that remained unreachable or misconfigured.
    pub still_unusable: usize,
}

/// Summary of one hourly missed-backup check pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MissingBackupsReport {
    /// Enabled scheduled backups (database/compose/web-server + volume) inspected.
    pub checked: usize,
    /// Alerts sent in this pass for schedules overdue past 1.5x their interval.
    pub alerted: usize,
}

// ---------------------------------------------------------------------------
// Destination usability state machine (BAK-015)
// ---------------------------------------------------------------------------

/// Mark `destination_id` unusable after a failed backup upload or connectivity
/// check, recording `reason`.
///
/// Emits a single [`NotificationEvent::BackupFailed`] alert when the
/// destination transitions into an unalerted unusable state (`alert_sent_at`
/// was `None`). Repeated failures while the destination remains unusable update
/// `last_error` and `last_checked_at` without sending duplicate alerts.
///
/// Returns `true` if this call raised an alert.
#[instrument(skip(db, reason), fields(destination_id))]
pub async fn mark_destination_unusable(
    db: &DatabaseConnection,
    destination_id: &str,
    reason: &str,
) -> bool {
    let outcome = record_destination_unusable(db, destination_id, reason).await;
    match outcome {
        Ok(Some((dest_name, organization_id))) => {
            warn!(
                destination_id,
                destination_name = %dest_name,
                error = reason,
                "S3 destination marked unusable; raising alert"
            );
            crate::notify_event(
                db,
                NotificationEvent::BackupFailed,
                destination_unusable_message(&dest_name, reason).organization(organization_id),
            )
            .await;
            true
        }
        Ok(None) => false,
        Err(e) => {
            warn!(
                destination_id,
                error = %e,
                "failed to persist unusable state on S3 destination"
            );
            false
        }
    }
}

/// Persist the unusable transition under a row lock so concurrent jobs cannot
/// raise two alerts for the same outage. Returns `Some(name)` only when this
/// call claimed the one alert for the outage.
async fn record_destination_unusable(
    db: &DatabaseConnection,
    destination_id: &str,
    reason: &str,
) -> Result<Option<(String, String)>, sea_orm::DbErr> {
    let tx = db.begin().await?;
    let Some(existing) = destination::Entity::find_by_id(destination_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await?
    else {
        tx.rollback().await?;
        return Ok(None);
    };

    let now = OffsetDateTime::now_utc();
    let should_alert = existing.alert_sent_at.is_none();
    let name = existing.name.clone();
    let organization_id = existing.organization_id.clone();
    let unusable_since = existing.unusable_since.unwrap_or(now);

    let mut active: destination::ActiveModel = existing.into();
    active.is_usable = Set(false);
    active.unusable_since = Set(Some(unusable_since));
    active.last_error = Set(Some(reason.to_owned()));
    active.last_checked_at = Set(Some(now));
    if should_alert {
        active.alert_sent_at = Set(Some(now));
    }
    active.update(&tx).await?;
    tx.commit().await?;

    Ok(should_alert.then_some((name, organization_id)))
}

/// Mark `destination_id` usable after a successful backup upload or
/// connectivity test, clearing `unusable_since`, `last_error`, and
/// `alert_sent_at`.
///
/// Returns `true` if the destination recovered from an unusable or alerted
/// state.
#[instrument(skip(db), fields(destination_id))]
pub async fn mark_destination_usable(db: &DatabaseConnection, destination_id: &str) -> bool {
    match record_destination_usable(db, destination_id).await {
        Ok(Some(dest_name)) => {
            info!(
                destination_id,
                destination_name = %dest_name,
                "S3 destination recovered and is usable again"
            );
            true
        }
        Ok(None) => false,
        Err(e) => {
            warn!(
                destination_id,
                error = %e,
                "failed to persist usable state on S3 destination"
            );
            false
        }
    }
}

async fn record_destination_usable(
    db: &DatabaseConnection,
    destination_id: &str,
) -> Result<Option<String>, sea_orm::DbErr> {
    let tx = db.begin().await?;
    let Some(existing) = destination::Entity::find_by_id(destination_id.to_owned())
        .lock(LockType::Update)
        .one(&tx)
        .await?
    else {
        tx.rollback().await?;
        return Ok(None);
    };

    let now = OffsetDateTime::now_utc();
    let recovered = !existing.is_usable
        || existing.unusable_since.is_some()
        || existing.last_error.is_some()
        || existing.alert_sent_at.is_some();
    let name = existing.name.clone();

    let mut active: destination::ActiveModel = existing.into();
    active.last_checked_at = Set(Some(now));
    if recovered {
        active.is_usable = Set(true);
        active.unusable_since = Set(None);
        active.last_error = Set(None);
        active.alert_sent_at = Set(None);
    }
    active.update(&tx).await?;
    tx.commit().await?;

    Ok(recovered.then_some(name))
}

/// Hourly pass: re-test every S3 destination marked unusable (`is_usable = false`).
///
/// Destinations that answer again are marked usable and have their outage/alert
/// state cleared. Failures refresh `last_error` and `last_checked_at` without
/// re-sending the outage alert. Stops when [`REVALIDATE_TIME_BUDGET`] elapses.
#[instrument(skip(db))]
pub async fn revalidate_unusable_destinations(db: &DatabaseConnection) -> RevalidationReport {
    let mut report = RevalidationReport::default();
    let unusable = match destination::Entity::find()
        .filter(destination::Column::IsUsable.eq(false))
        .order_by_asc(destination::Column::DestinationId)
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "failed to load unusable S3 destinations for revalidation");
            return report;
        }
    };

    let started = Instant::now();
    for dest in unusable {
        if started.elapsed() >= REVALIDATE_TIME_BUDGET {
            warn!(
                checked = report.checked,
                "stopping S3 destination revalidation pass after time budget"
            );
            break;
        }
        report.checked += 1;
        match test_stored_destination(&dest).await {
            Ok(()) => {
                mark_destination_usable(db, &dest.destination_id).await;
                report.recovered += 1;
            }
            Err(reason) => {
                mark_destination_unusable(db, &dest.destination_id, &reason).await;
                report.still_unusable += 1;
            }
        }
    }

    if report.checked > 0 {
        info!(
            checked = report.checked,
            recovered = report.recovered,
            still_unusable = report.still_unusable,
            "unusable S3 destination revalidation pass complete"
        );
    }
    report
}

/// Decrypt credentials and perform a bounded connectivity check (`list_objects`)
/// against `dest`.
async fn test_stored_destination(dest: &destination::Model) -> Result<(), String> {
    let access_key = crate::secrets::decrypt_stored(&dest.access_key)
        .map_err(|e| format!("failed to decrypt destination access key: {e}"))?;
    let secret_key = crate::secrets::decrypt_stored(&dest.secret_access_key)
        .map_err(|e| format!("failed to decrypt destination secret key: {e}"))?;
    let s3 = S3Service::for_destination(dest, &access_key, &secret_key)
        .await
        .map_err(|e| format!("S3 configuration error: {e}"))?;
    match tokio::time::timeout(REVALIDATE_PER_DEST_TIMEOUT, s3.list_objects("")).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(format!("S3 connectivity test failed: {e}")),
        Err(_) => Err(format!(
            "S3 connectivity test timed out after {}s",
            REVALIDATE_PER_DEST_TIMEOUT.as_secs()
        )),
    }
}

// ---------------------------------------------------------------------------
// Missed backup detection (BAK-014)
// ---------------------------------------------------------------------------

/// Record that `backup_id` (a `backup` row when `!is_volume`, or a
/// `volume_backup` row when `is_volume`) completed successfully, updating
/// `last_success_at` and clearing `missing_alert_sent_at`.
#[instrument(skip(db), fields(backup_id, is_volume))]
pub async fn record_backup_success(db: &DatabaseConnection, backup_id: &str, is_volume: bool) {
    let now = OffsetDateTime::now_utc();
    let res = if is_volume {
        volume_backup::Entity::update_many()
            .col_expr(volume_backup::Column::LastSuccessAt, Expr::value(Some(now)))
            .col_expr(
                volume_backup::Column::MissingAlertSentAt,
                Expr::value(Option::<OffsetDateTime>::None),
            )
            .filter(volume_backup::Column::VolumeBackupId.eq(backup_id))
            .exec(db)
            .await
    } else {
        backup::Entity::update_many()
            .col_expr(backup::Column::LastSuccessAt, Expr::value(Some(now)))
            .col_expr(
                backup::Column::MissingAlertSentAt,
                Expr::value(Option::<OffsetDateTime>::None),
            )
            .filter(backup::Column::BackupId.eq(backup_id))
            .exec(db)
            .await
    };

    if let Err(e) = res {
        warn!(
            backup_id,
            is_volume,
            error = %e,
            "failed to update last_success_at after successful backup"
        );
    }
}

/// Compute the interval in seconds between consecutive scheduled occurrences of
/// `cron` in `tz` around `now`.
///
/// Uses the gap between the last two occurrences at or before `now` so
/// schedules with uneven gaps (such as weekday-only crons across a weekend)
/// measure the window that just elapsed, falling back to the gap around the
/// next occurrence when fewer than two past occurrences exist.
#[must_use]
pub fn cron_interval_secs(cron: &str, tz: chrono_tz::Tz, now: DateTime<Utc>) -> Option<i64> {
    let prev1 = crate::timezone::previous_run_in_timezone(cron, tz, now);
    if let Some(p1) = prev1 {
        let p1_utc = p1.with_timezone(&Utc);
        if let Some(p2) =
            crate::timezone::previous_run_in_timezone(cron, tz, p1_utc - TimeDelta::seconds(1))
        {
            let secs = (p1_utc - p2.with_timezone(&Utc)).num_seconds();
            if secs > 0 {
                return Some(secs);
            }
        }
        if let Some(n1) = crate::timezone::next_run_in_timezone(cron, tz, p1_utc) {
            let secs = (n1.with_timezone(&Utc) - p1_utc).num_seconds();
            if secs > 0 {
                return Some(secs);
            }
        }
    }

    let n1 = crate::timezone::next_run_in_timezone(cron, tz, now)?.with_timezone(&Utc);
    let n2 = crate::timezone::next_run_in_timezone(cron, tz, n1)?.with_timezone(&Utc);
    let secs = (n2 - n1).num_seconds();
    (secs > 0).then_some(secs)
}

/// Return 1.5 times `interval_secs` as a [`TimeDelta`], clamped to at least 1s.
#[must_use]
pub fn missed_threshold(interval_secs: i64) -> TimeDelta {
    let scaled = i128::from(interval_secs).saturating_mul(3) / 2;
    let clamped = i64::try_from(scaled.clamp(1, i128::from(i64::MAX))).unwrap_or(i64::MAX);
    TimeDelta::seconds(clamped)
}

/// Render a duration as a short human-readable span for missed-backup alerts.
#[must_use]
pub fn format_duration(span: TimeDelta) -> String {
    let total_secs = span.num_seconds().max(1);
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;

    let mut parts = Vec::new();
    if days > 0 {
        parts.push(if days == 1 { "1 day".to_owned() } else { format!("{days} days") });
    }
    if hours > 0 {
        parts.push(if hours == 1 { "1 hour".to_owned() } else { format!("{hours} hours") });
    }
    if mins > 0 && days == 0 {
        parts.push(if mins == 1 { "1 minute".to_owned() } else { format!("{mins} minutes") });
    }
    if secs > 0 && days == 0 && hours == 0 {
        parts.push(if secs == 1 { "1 second".to_owned() } else { format!("{secs} seconds") });
    }
    if parts.is_empty() { "1 second".to_owned() } else { parts.join(" ") }
}

/// Convert a `time::OffsetDateTime` stored by SeaORM into a `chrono::DateTime<Utc>`.
fn to_chrono_utc(dt: OffsetDateTime) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(dt.unix_timestamp(), dt.nanosecond())
}

/// Hourly pass: check every enabled scheduled `backup` and `volume_backup`,
/// alerting once when a schedule has no successful run within 1.5 times its
/// cron interval.
#[instrument(skip(db))]
pub async fn check_missing_backups(db: &DatabaseConnection) -> MissingBackupsReport {
    let tz = crate::timezone::resolve_instance_timezone(db).await;
    let now = Utc::now();
    let mut report = MissingBackupsReport::default();

    check_database_backups(db, tz, now, &mut report).await;
    check_volume_backups(db, tz, now, &mut report).await;

    if report.alerted > 0 {
        info!(
            checked = report.checked,
            alerted = report.alerted,
            "missed backup detection pass complete"
        );
    } else {
        debug!(checked = report.checked, "missed backup detection pass complete (all on schedule)");
    }
    report
}

async fn check_database_backups(
    db: &DatabaseConnection,
    tz: chrono_tz::Tz,
    now: DateTime<Utc>,
    report: &mut MissingBackupsReport,
) {
    let rows = match backup::Entity::find().filter(backup::Column::Enabled.eq(true)).all(db).await {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "failed to load scheduled backups for missed-backup check");
            return;
        }
    };

    for row in rows {
        let schedule = row.schedule.trim();
        if schedule.is_empty() {
            continue;
        }
        let Some(interval_secs) = cron_interval_secs(schedule, tz, now) else {
            debug!(
                backup_id = %row.backup_id,
                schedule,
                "skipping missed-backup check: cron expression has no computable interval"
            );
            continue;
        };
        report.checked += 1;

        let threshold = missed_threshold(interval_secs);
        let last_success = match resolve_backup_last_success(db, &row).await {
            Ok(ts) => ts,
            Err(e) => {
                warn!(
                    backup_id = %row.backup_id,
                    error = %e,
                    "failed to read execution history for missed-backup check"
                );
                continue;
            }
        };

        let baseline = if let Some(at) = last_success {
            at
        } else {
            let cron_key = format!("backup:{}", row.backup_id);
            let registered = cron_entry::Entity::find_by_id(cron_key)
                .one(db)
                .await
                .ok()
                .flatten()
                .and_then(|entry| to_chrono_utc(entry.first_registered_at));
            registered.or_else(|| to_chrono_utc(row.created_at)).unwrap_or(now)
        };

        if now - baseline <= threshold {
            continue;
        }
        if row.missing_alert_sent_at.is_some() {
            continue;
        }

        // Claim the single alert atomically so overlapping passes never double-alert.
        let claimed = backup::Entity::update_many()
            .col_expr(
                backup::Column::MissingAlertSentAt,
                Expr::value(Some(OffsetDateTime::now_utc())),
            )
            .filter(backup::Column::BackupId.eq(row.backup_id.as_str()))
            .filter(backup::Column::MissingAlertSentAt.is_null())
            .exec(db)
            .await;

        match claimed {
            Ok(res) if res.rows_affected == 1 => {
                let expected_within = format_duration(threshold);
                let last_str = last_success.map(|dt| dt.to_rfc3339());
                warn!(
                    backup_id = %row.backup_id,
                    app_name = %row.app_name,
                    expected_within = %expected_within,
                    last_success_at = ?last_str,
                    "scheduled backup missed its 1.5x interval window; raising alert"
                );
                crate::notify_event(
                    db,
                    NotificationEvent::BackupFailed,
                    backup_missing_message(&row.app_name, &expected_within, last_str.as_deref())
                        .service(&row.app_name),
                )
                .await;
                report.alerted += 1;
            }
            Ok(_) => {}
            Err(e) => {
                warn!(
                    backup_id = %row.backup_id,
                    error = %e,
                    "failed to record missing_alert_sent_at on backup row"
                );
            }
        }
    }
}

async fn resolve_backup_last_success(
    db: &DatabaseConnection,
    row: &backup::Model,
) -> Result<Option<DateTime<Utc>>, sea_orm::DbErr> {
    if let Some(at) = row.last_success_at.and_then(to_chrono_utc) {
        return Ok(Some(at));
    }
    let latest_done = backup_execution::Entity::find()
        .filter(backup_execution::Column::BackupId.eq(row.backup_id.as_str()))
        .filter(backup_execution::Column::Status.eq(JobStatus::Done))
        .order_by_desc(backup_execution::Column::FinishedAt)
        .order_by_desc(backup_execution::Column::CreatedAt)
        .one(db)
        .await?;
    Ok(latest_done
        .and_then(|exec| exec.finished_at.or(Some(exec.created_at)).and_then(to_chrono_utc)))
}

async fn check_volume_backups(
    db: &DatabaseConnection,
    tz: chrono_tz::Tz,
    now: DateTime<Utc>,
    report: &mut MissingBackupsReport,
) {
    let rows = match volume_backup::Entity::find()
        .filter(volume_backup::Column::Enabled.eq(true))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "failed to load scheduled volume backups for missed-backup check");
            return;
        }
    };

    for row in rows {
        let schedule = row.cron_expression.trim();
        if schedule.is_empty() {
            continue;
        }
        let Some(interval_secs) = cron_interval_secs(schedule, tz, now) else {
            debug!(
                volume_backup_id = %row.volume_backup_id,
                schedule,
                "skipping missed-backup check: volume backup cron has no computable interval"
            );
            continue;
        };
        report.checked += 1;

        let threshold = missed_threshold(interval_secs);
        let last_success = row.last_success_at.and_then(to_chrono_utc);
        let baseline = if let Some(at) = last_success {
            at
        } else {
            let cron_key = format!("volume_backup:{}", row.volume_backup_id);
            let registered = cron_entry::Entity::find_by_id(cron_key)
                .one(db)
                .await
                .ok()
                .flatten()
                .and_then(|entry| to_chrono_utc(entry.first_registered_at));
            registered
                .or_else(|| {
                    DateTime::parse_from_rfc3339(&row.created_at)
                        .ok()
                        .map(|dt| dt.with_timezone(&Utc))
                })
                .unwrap_or(now)
        };

        if now - baseline <= threshold {
            continue;
        }
        if row.missing_alert_sent_at.is_some() {
            continue;
        }

        let claimed = volume_backup::Entity::update_many()
            .col_expr(
                volume_backup::Column::MissingAlertSentAt,
                Expr::value(Some(OffsetDateTime::now_utc())),
            )
            .filter(volume_backup::Column::VolumeBackupId.eq(row.volume_backup_id.as_str()))
            .filter(volume_backup::Column::MissingAlertSentAt.is_null())
            .exec(db)
            .await;

        match claimed {
            Ok(res) if res.rows_affected == 1 => {
                let expected_within = format_duration(threshold);
                let last_str = last_success.map(|dt| dt.to_rfc3339());
                let label = if row.name.trim().is_empty() { &row.app_name } else { &row.name };
                warn!(
                    volume_backup_id = %row.volume_backup_id,
                    name = %label,
                    expected_within = %expected_within,
                    last_success_at = ?last_str,
                    "scheduled volume backup missed its 1.5x interval window; raising alert"
                );
                crate::notify_event(
                    db,
                    NotificationEvent::BackupFailed,
                    backup_missing_message(label, &expected_within, last_str.as_deref())
                        .service(&row.app_name),
                )
                .await;
                report.alerted += 1;
            }
            Ok(_) => {}
            Err(e) => {
                warn!(
                    volume_backup_id = %row.volume_backup_id,
                    error = %e,
                    "failed to record missing_alert_sent_at on volume_backup row"
                );
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
    use oxploy_infra::db::services::infra::{create_backup, create_destination};
    use oxploy_test_support::db::create_test_db;
    use oxploy_test_support::skip_without_database;
    use sea_orm::ActiveModelTrait;

    /// One scheduled Postgres backup made `age` before now, with no run.
    async fn overdue_backup(
        db: &DatabaseConnection,
        destination_id: &str,
        app_name: &str,
        age: time::Duration,
    ) -> backup::Model {
        let made = create_backup(
            db,
            app_name.to_owned(),
            "* * * * *".to_owned(),
            "app".to_owned(),
            String::new(),
            destination_id.to_owned(),
            BackupType::Database,
            DatabaseType::Postgres,
        )
        .await
        .unwrap();
        let mut active: backup::ActiveModel = made.clone().into();
        active.created_at = Set(OffsetDateTime::now_utc() - age);
        active.update(db).await.unwrap();
        made
    }

    /// P08.S04, BAK-014: an enabled schedule with no success within 1.5
    /// times its one-minute interval alerts once, a fresh schedule does
    /// not, and the next pass does not alert again for the same miss.
    #[tokio::test]
    async fn a_missed_schedule_alerts_once_and_a_fresh_one_does_not() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let destination = create_destination(
            &db,
            "s3".to_owned(),
            "any".to_owned(),
            "any".to_owned(),
            "e2e-missed".to_owned(),
            "us-east-1".to_owned(),
            "http://127.0.0.1:9".to_owned(),
            "org-1".to_owned(),
        )
        .await
        .unwrap();
        let overdue =
            overdue_backup(&db, &destination.destination_id, "pgmissed", time::Duration::hours(1))
                .await;
        let fresh =
            overdue_backup(&db, &destination.destination_id, "pgfresh", time::Duration::seconds(5))
                .await;

        let first = check_missing_backups(&db).await;
        assert_eq!(first.alerted, 1, "one overdue schedule alerts: {first:?}");
        let stored =
            backup::Entity::find_by_id(overdue.backup_id.clone()).one(&db).await.unwrap().unwrap();
        assert!(stored.missing_alert_sent_at.is_some(), "the alert is recorded on the row");
        let stored_fresh =
            backup::Entity::find_by_id(fresh.backup_id.clone()).one(&db).await.unwrap().unwrap();
        assert!(stored_fresh.missing_alert_sent_at.is_none(), "the fresh schedule is not alerted");

        let second = check_missing_backups(&db).await;
        assert_eq!(second.alerted, 0, "the same miss never alerts twice: {second:?}");
    }
}
