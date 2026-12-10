//! Persistent alert throttling and state-change dispatch (NTF-019, NTF-020;
//! P13.S02).
//!
//! Alerts are keyed by `(event, resource_type, resource_id)` and persisted in
//! Postgres (`notification_throttle`) so state survives restarts and concurrent
//! checks across workers do not emit duplicate notifications:
//!
//! - **State change (`ok` → `firing`):** sends one alert immediately.
//! - **Persistent firing:** suppresses repeated alerts until the configured
//!   re-alert interval elapses (default [`DEFAULT_REALERT_INTERVAL`], 6 hours).
//! - **Recovery (`firing` → `ok`):** sends one recovery message; subsequent
//!   healthy observations while already `ok` send nothing.
//! - **Throttle-exempt events:** deployment and backup results
//!   ([`NotificationEvent::is_throttle_exempt`]) are always dispatched
//!   immediately and never throttled.

use std::time::Duration;

use oxploy_infra::db::entities::notification_throttle;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    QuerySelect, Set, TransactionTrait,
    sea_query::{LockType, OnConflict},
};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::NotificationError;
use crate::fanout::{self, FanoutReport};
use crate::types::{NotificationEvent, NotificationMessage};

/// Default interval between repeated alerts while a condition stays firing:
/// 6 hours (21,600 seconds).
pub const DEFAULT_REALERT_INTERVAL: Duration = Duration::from_hours(6);

const MAX_DETAIL_LEN: usize = 512;

/// Identifies an alert condition by its event category and target resource.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AlertKey {
    /// Event category of the alert.
    pub event: NotificationEvent,
    /// Resource kind (for example `"server"`, `"application"`, `"server_metric"`).
    pub resource_type: String,
    /// Resource identifier within `resource_type`.
    pub resource_id: String,
}

impl AlertKey {
    /// Create a new alert key from an event, resource kind, and resource ID.
    #[must_use]
    pub fn new(
        event: NotificationEvent,
        resource_type: impl Into<String>,
        resource_id: impl Into<String>,
    ) -> Self {
        Self { event, resource_type: resource_type.into(), resource_id: resource_id.into() }
    }

    /// Key an alert against a server (`"local"` or a remote server ID).
    #[must_use]
    pub fn server(event: NotificationEvent, server_id: impl Into<String>) -> Self {
        Self::new(event, "server", server_id)
    }

    /// Key an alert against an application.
    #[must_use]
    pub fn application(event: NotificationEvent, application_id: impl Into<String>) -> Self {
        Self::new(event, "application", application_id)
    }

    /// Key a threshold alert against one metric of one server (for example
    /// `"local:cpu"`).
    #[must_use]
    pub fn server_metric(event: NotificationEvent, server_id: &str, metric: &str) -> Self {
        Self::new(event, "server_metric", format!("{server_id}:{metric}"))
    }

    /// Key an alert against a backup schedule.
    #[must_use]
    pub fn backup(event: NotificationEvent, backup_id: impl Into<String>) -> Self {
        Self::new(event, "backup", backup_id)
    }

    /// Key an alert against an S3 destination.
    #[must_use]
    pub fn destination(event: NotificationEvent, destination_id: impl Into<String>) -> Self {
        Self::new(event, "destination", destination_id)
    }

    /// Key an alert against a TLS certificate.
    #[must_use]
    pub fn certificate(event: NotificationEvent, certificate_id: impl Into<String>) -> Self {
        Self::new(event, "certificate", certificate_id)
    }

    /// Key an alert against a scheduled task.
    #[must_use]
    pub fn schedule(event: NotificationEvent, schedule_id: impl Into<String>) -> Self {
        Self::new(event, "schedule", schedule_id)
    }

    fn pk(&self) -> (String, String, String) {
        (self.event.as_str().to_owned(), self.resource_type.clone(), self.resource_id.clone())
    }
}

/// Controls how often a persistently firing alert may be re-sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThrottlePolicy {
    /// Minimum time a firing condition must persist before another alert is
    /// sent. Defaults to `Some(DEFAULT_REALERT_INTERVAL)` (6 hours). `None`
    /// suppresses all re-alerts until the condition recovers.
    pub realert_interval: Option<Duration>,
}

impl Default for ThrottlePolicy {
    fn default() -> Self {
        Self { realert_interval: Some(DEFAULT_REALERT_INTERVAL) }
    }
}

impl ThrottlePolicy {
    /// Re-alert while firing whenever at least `interval` has passed since the
    /// last alert.
    #[must_use]
    pub fn every(interval: Duration) -> Self {
        Self { realert_interval: Some(interval) }
    }

    /// Alert once on transition to firing and suppress all further alerts until
    /// a recovery occurs.
    #[must_use]
    pub fn once_until_recovery() -> Self {
        Self { realert_interval: None }
    }
}

/// Persisted state of a tracked alert key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertState {
    /// The condition is healthy or resolved.
    Ok,
    /// The condition is currently failing / active.
    Firing,
}

impl AlertState {
    /// Canonical database string representation.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Firing => "firing",
        }
    }

    /// Parse a stored state string (`"firing"` maps to [`Self::Firing`];
    /// anything else maps to [`Self::Ok`]).
    #[must_use]
    pub fn parse(value: &str) -> Self {
        if value == "firing" { Self::Firing } else { Self::Ok }
    }
}

/// Snapshot of a persisted `notification_throttle` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThrottleRecord {
    /// Current state (`Ok` or `Firing`).
    pub state: AlertState,
    /// When the current firing episode began (`None` when `Ok`).
    pub first_triggered_at: Option<OffsetDateTime>,
    /// When the last alert for the current firing episode was sent.
    pub last_sent_at: Option<OffsetDateTime>,
    /// When the last recovery notification was sent.
    pub last_recovered_at: Option<OffsetDateTime>,
    /// Number of firing observations recorded in the current episode.
    pub consecutive_triggers: i32,
    /// Truncated detail of the most recent firing observation.
    pub last_detail: Option<String>,
    /// Timestamp of the last write to this row.
    pub updated_at: OffsetDateTime,
}

impl From<notification_throttle::Model> for ThrottleRecord {
    fn from(row: notification_throttle::Model) -> Self {
        Self {
            state: AlertState::parse(&row.state),
            first_triggered_at: row.first_triggered_at,
            last_sent_at: row.last_sent_at,
            last_recovered_at: row.last_recovered_at,
            consecutive_triggers: row.consecutive_triggers,
            last_detail: row.last_detail,
            updated_at: row.updated_at,
        }
    }
}

/// Reason a firing alert was allowed through the throttle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendReason {
    /// Deployment or backup result event: never throttled.
    Exempt,
    /// Condition transitioned from `Ok` (or unseen) to `Firing`.
    StateChanged,
    /// Condition remained `Firing` past the configured re-alert interval.
    RealertIntervalElapsed,
}

/// Outcome of evaluating a firing or recovery observation against the
/// persistent Postgres throttle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrottleOutcome {
    /// A firing alert was dispatched to subscribed channels.
    Sent {
        /// Why the alert was dispatched.
        reason: SendReason,
        /// Delivery counts from channel fan-out.
        report: FanoutReport,
    },
    /// Condition is already firing and the re-alert interval has not elapsed;
    /// nothing was sent.
    Suppressed {
        /// Total firing observations recorded in this episode (including this one).
        consecutive_triggers: i32,
    },
    /// Condition transitioned from `Firing` to `Ok` and one recovery message
    /// was dispatched.
    Recovered {
        /// Delivery counts from channel fan-out.
        report: FanoutReport,
        /// Total firing observations recorded before recovery.
        triggers_before_recovery: i32,
    },
    /// A recovery was reported when the key was not firing; nothing was sent.
    NotFiring,
}

impl ThrottleOutcome {
    /// Returns `true` when a notification was dispatched (either firing or
    /// recovery).
    #[must_use]
    pub fn was_sent(&self) -> bool {
        matches!(self, Self::Sent { .. } | Self::Recovered { .. })
    }

    /// Returns `true` when an active firing alert was suppressed by the
    /// throttle.
    #[must_use]
    pub fn is_suppressed(&self) -> bool {
        matches!(self, Self::Suppressed { .. })
    }

    /// Returns the fan-out delivery report when a notification was dispatched.
    #[must_use]
    pub fn report(&self) -> Option<FanoutReport> {
        match self {
            Self::Sent { report, .. } | Self::Recovered { report, .. } => Some(*report),
            Self::Suppressed { .. } | Self::NotFiring => None,
        }
    }
}

/// Returns `true` when a condition that is already firing is due for a
/// re-alert at `now` under `policy`.
#[must_use]
pub fn should_realert(
    policy: ThrottlePolicy,
    last_sent_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    let Some(interval) = policy.realert_interval else {
        return false;
    };
    let Some(last_sent) = last_sent_at else {
        return true;
    };
    let threshold = time::Duration::try_from(interval).unwrap_or(time::Duration::MAX);
    (now - last_sent) >= threshold
}

/// Report a firing condition for `key` at the current UTC time.
///
/// Deployment and backup results ([`NotificationEvent::is_throttle_exempt`])
/// bypass throttling and are always dispatched immediately. All other events
/// transition `ok` → `firing` once in Postgres, suppress duplicates until
/// `policy.realert_interval` elapses, and survive restarts.
///
/// # Errors
///
/// Returns [`NotificationError`] if Postgres cannot be read or updated.
pub async fn dispatch_firing(
    db: &DatabaseConnection,
    key: &AlertKey,
    message: &NotificationMessage,
    policy: ThrottlePolicy,
) -> Result<ThrottleOutcome, NotificationError> {
    dispatch_firing_at(db, key, message, policy, OffsetDateTime::now_utc()).await
}

/// Deterministic-clock variant of [`dispatch_firing`], evaluating transitions
/// and re-alert intervals against `now`.
///
/// # Errors
///
/// Returns [`NotificationError`] if Postgres cannot be read or updated.
#[instrument(
    skip(db, message),
    fields(
        event = key.event.as_str(),
        resource_type = %key.resource_type,
        resource_id = %key.resource_id
    )
)]
pub async fn dispatch_firing_at(
    db: &DatabaseConnection,
    key: &AlertKey,
    message: &NotificationMessage,
    policy: ThrottlePolicy,
    now: OffsetDateTime,
) -> Result<ThrottleOutcome, NotificationError> {
    if key.event.is_throttle_exempt() {
        let report = fanout::dispatch_event_without_history(db, key.event, message).await?;
        let (state, resolution, actor) = if key.event == NotificationEvent::WeeklyDigest {
            (crate::alert_history::AlertHistoryState::Resolved, Some("delivered"), Some("system"))
        } else {
            (crate::alert_history::AlertHistoryState::Open, None, None)
        };
        if let Err(e) = crate::alert_history::record_alert_at(
            db,
            key.event,
            Some(&key.resource_type),
            Some(&key.resource_id),
            message,
            report,
            state,
            resolution,
            actor,
            now,
        )
        .await
        {
            tracing::warn!(
                event = key.event.as_str(),
                resource_type = %key.resource_type,
                resource_id = %key.resource_id,
                error = %e,
                "failed to record throttle-exempt alert in alert_history"
            );
        }
        return Ok(ThrottleOutcome::Sent { reason: SendReason::Exempt, report });
    }

    let detail = summarize_detail(message);
    match claim_firing(db, key, policy, detail, now).await? {
        FiringClaim::Send { reason, previous } => {
            match fanout::dispatch_event_without_history(db, key.event, message).await {
                Ok(report) => {
                    if let Err(e) =
                        crate::alert_history::record_firing_alert(db, key, message, report, now)
                            .await
                    {
                        tracing::warn!(
                            event = key.event.as_str(),
                            resource_type = %key.resource_type,
                            resource_id = %key.resource_id,
                            error = %e,
                            "failed to record firing alert in alert_history"
                        );
                    }
                    Ok(ThrottleOutcome::Sent { reason, report })
                }
                Err(err) => {
                    restore_snapshot(db, &previous, AlertState::Firing, now).await;
                    Err(err)
                }
            }
        }
        FiringClaim::Suppressed { consecutive_triggers } => {
            if let Err(e) = crate::alert_history::bump_open_alert(db, key, message, now).await {
                tracing::warn!(
                    event = key.event.as_str(),
                    resource_type = %key.resource_type,
                    resource_id = %key.resource_id,
                    error = %e,
                    "failed to bump suppressed alert occurrence count in alert_history"
                );
            }
            tracing::debug!(
                event = key.event.as_str(),
                resource_type = %key.resource_type,
                resource_id = %key.resource_id,
                consecutive_triggers,
                "suppressing throttled alert within re-alert interval"
            );
            Ok(ThrottleOutcome::Suppressed { consecutive_triggers })
        }
    }
}

/// Report that the condition for `key` has recovered at the current UTC time.
///
/// If `key` was firing in Postgres, atomically transitions it to `ok` and
/// dispatches `recovery_message` once. Repeated healthy reports while already
/// `ok` (including across restarts) send nothing.
///
/// # Errors
///
/// Returns [`NotificationError`] if Postgres cannot be read or updated.
pub async fn dispatch_recovery(
    db: &DatabaseConnection,
    key: &AlertKey,
    recovery_message: &NotificationMessage,
) -> Result<ThrottleOutcome, NotificationError> {
    dispatch_recovery_at(db, key, recovery_message, OffsetDateTime::now_utc()).await
}

/// Deterministic-clock variant of [`dispatch_recovery`], recording `now` as
/// `last_recovered_at` and `updated_at`.
///
/// # Errors
///
/// Returns [`NotificationError`] if Postgres cannot be read or updated.
#[instrument(
    skip(db, recovery_message),
    fields(
        event = key.event.as_str(),
        resource_type = %key.resource_type,
        resource_id = %key.resource_id
    )
)]
pub async fn dispatch_recovery_at(
    db: &DatabaseConnection,
    key: &AlertKey,
    recovery_message: &NotificationMessage,
    now: OffsetDateTime,
) -> Result<ThrottleOutcome, NotificationError> {
    if key.event.is_throttle_exempt() {
        return Ok(ThrottleOutcome::NotFiring);
    }

    let Some(claim) = claim_recovery(db, key, now).await? else {
        return Ok(ThrottleOutcome::NotFiring);
    };

    match fanout::dispatch_event_without_history(db, key.event, recovery_message).await {
        Ok(report) => {
            if let Err(e) =
                crate::alert_history::resolve_open_alerts(db, key, "recovered", Some("system"), now)
                    .await
            {
                tracing::warn!(
                    event = key.event.as_str(),
                    resource_type = %key.resource_type,
                    resource_id = %key.resource_id,
                    error = %e,
                    "failed to resolve alert in alert_history on recovery"
                );
            }
            Ok(ThrottleOutcome::Recovered {
                report,
                triggers_before_recovery: claim.triggers_before_recovery,
            })
        }
        Err(err) => {
            restore_snapshot(db, &claim.previous, AlertState::Ok, now).await;
            Err(err)
        }
    }
}

/// Best-effort wrapper around [`dispatch_firing`]: logs and swallows errors so
/// a broken notification table or channel never fails the caller.
pub async fn notify_firing(
    db: &DatabaseConnection,
    key: &AlertKey,
    message: NotificationMessage,
    policy: ThrottlePolicy,
) -> Option<ThrottleOutcome> {
    match dispatch_firing(db, key, &message, policy).await {
        Ok(outcome) => Some(outcome),
        Err(e) => {
            tracing::warn!(
                event = key.event.as_str(),
                resource_type = %key.resource_type,
                resource_id = %key.resource_id,
                error = %e,
                "throttled notification dispatch failed"
            );
            None
        }
    }
}

/// Best-effort wrapper around [`dispatch_recovery`]: logs and swallows errors
/// so a broken notification table or channel never fails the caller.
pub async fn notify_recovery(
    db: &DatabaseConnection,
    key: &AlertKey,
    recovery_message: NotificationMessage,
) -> Option<ThrottleOutcome> {
    match dispatch_recovery(db, key, &recovery_message).await {
        Ok(outcome) => Some(outcome),
        Err(e) => {
            tracing::warn!(
                event = key.event.as_str(),
                resource_type = %key.resource_type,
                resource_id = %key.resource_id,
                error = %e,
                "recovery notification dispatch failed"
            );
            None
        }
    }
}

/// Read the persisted throttle record for `key`, if one exists.
///
/// # Errors
///
/// Returns [`NotificationError`] when Postgres cannot be queried.
pub async fn current_state(
    db: &DatabaseConnection,
    key: &AlertKey,
) -> Result<Option<ThrottleRecord>, NotificationError> {
    let row = notification_throttle::Entity::find_by_id(key.pk())
        .one(db)
        .await
        .map_err(|e| db_err(&e))?;
    Ok(row.map(ThrottleRecord::from))
}

/// Returns `true` when `key` is currently stored as [`AlertState::Firing`] in
/// Postgres.
///
/// # Errors
///
/// Returns [`NotificationError`] when Postgres cannot be queried.
pub async fn is_firing(db: &DatabaseConnection, key: &AlertKey) -> Result<bool, NotificationError> {
    Ok(current_state(db, key).await?.is_some_and(|record| record.state == AlertState::Firing))
}

/// Remove the persisted throttle row for `key`, returning `true` when a row was
/// deleted.
///
/// # Errors
///
/// Returns [`NotificationError`] when Postgres cannot be updated.
pub async fn clear(db: &DatabaseConnection, key: &AlertKey) -> Result<bool, NotificationError> {
    let res = notification_throttle::Entity::delete_by_id(key.pk())
        .exec(db)
        .await
        .map_err(|e| db_err(&e))?;
    Ok(res.rows_affected > 0)
}

/// Delete every persisted throttle row belonging to `(resource_type,
/// resource_id)` (for example when a server or application is deleted).
///
/// # Errors
///
/// Returns [`NotificationError`] when Postgres cannot be updated.
pub async fn clear_resource(
    db: &DatabaseConnection,
    resource_type: &str,
    resource_id: &str,
) -> Result<u64, NotificationError> {
    let res = notification_throttle::Entity::delete_many()
        .filter(notification_throttle::Column::ResourceType.eq(resource_type))
        .filter(notification_throttle::Column::ResourceId.eq(resource_id))
        .exec(db)
        .await
        .map_err(|e| db_err(&e))?;
    Ok(res.rows_affected)
}

// ---------------------------------------------------------------------------
// Internal Postgres transaction helpers
// ---------------------------------------------------------------------------

enum FiringClaim {
    Send { reason: SendReason, previous: notification_throttle::Model },
    Suppressed { consecutive_triggers: i32 },
}

struct RecoveryClaim {
    previous: notification_throttle::Model,
    triggers_before_recovery: i32,
}

async fn claim_firing(
    db: &DatabaseConnection,
    key: &AlertKey,
    policy: ThrottlePolicy,
    detail: Option<String>,
    now: OffsetDateTime,
) -> Result<FiringClaim, NotificationError> {
    let tx = db.begin().await.map_err(|e| db_err(&e))?;

    let seed = notification_throttle::ActiveModel {
        event: Set(key.event.as_str().to_owned()),
        resource_type: Set(key.resource_type.clone()),
        resource_id: Set(key.resource_id.clone()),
        state: Set(AlertState::Ok.as_str().to_owned()),
        first_triggered_at: Set(None),
        last_sent_at: Set(None),
        last_recovered_at: Set(None),
        consecutive_triggers: Set(0),
        last_detail: Set(None),
        updated_at: Set(now),
    };
    match notification_throttle::Entity::insert(seed)
        .on_conflict(
            OnConflict::columns([
                notification_throttle::Column::Event,
                notification_throttle::Column::ResourceType,
                notification_throttle::Column::ResourceId,
            ])
            .do_nothing()
            .to_owned(),
        )
        .exec(&tx)
        .await
    {
        Ok(_) | Err(DbErr::RecordNotInserted) => {}
        Err(e) => return Err(db_err(&e)),
    }

    let existing = notification_throttle::Entity::find_by_id(key.pk())
        .lock(LockType::Update)
        .one(&tx)
        .await
        .map_err(|e| db_err(&e))?
        .ok_or_else(|| {
            NotificationError::config("throttle", "throttle row missing after insert")
        })?;

    let previous = existing.clone();
    let was_firing = AlertState::parse(&existing.state) == AlertState::Firing;

    let claim = if was_firing {
        let next_triggers = existing.consecutive_triggers.saturating_add(1);
        let realert = should_realert(policy, existing.last_sent_at, now);
        let mut active: notification_throttle::ActiveModel = existing.into();
        active.consecutive_triggers = Set(next_triggers);
        active.last_detail = Set(detail);
        active.updated_at = Set(now);
        if realert {
            active.last_sent_at = Set(Some(now));
        }
        active.update(&tx).await.map_err(|e| db_err(&e))?;
        if realert {
            FiringClaim::Send { reason: SendReason::RealertIntervalElapsed, previous }
        } else {
            FiringClaim::Suppressed { consecutive_triggers: next_triggers }
        }
    } else {
        let mut active: notification_throttle::ActiveModel = existing.into();
        active.state = Set(AlertState::Firing.as_str().to_owned());
        active.first_triggered_at = Set(Some(now));
        active.last_sent_at = Set(Some(now));
        active.consecutive_triggers = Set(1);
        active.last_detail = Set(detail);
        active.updated_at = Set(now);
        active.update(&tx).await.map_err(|e| db_err(&e))?;
        FiringClaim::Send { reason: SendReason::StateChanged, previous }
    };

    tx.commit().await.map_err(|e| db_err(&e))?;
    Ok(claim)
}

async fn claim_recovery(
    db: &DatabaseConnection,
    key: &AlertKey,
    now: OffsetDateTime,
) -> Result<Option<RecoveryClaim>, NotificationError> {
    let tx = db.begin().await.map_err(|e| db_err(&e))?;

    let Some(existing) = notification_throttle::Entity::find_by_id(key.pk())
        .lock(LockType::Update)
        .one(&tx)
        .await
        .map_err(|e| db_err(&e))?
    else {
        tx.rollback().await.map_err(|e| db_err(&e))?;
        return Ok(None);
    };

    if AlertState::parse(&existing.state) != AlertState::Firing {
        tx.rollback().await.map_err(|e| db_err(&e))?;
        return Ok(None);
    }

    let previous = existing.clone();
    let triggers_before_recovery = existing.consecutive_triggers;

    let mut active: notification_throttle::ActiveModel = existing.into();
    active.state = Set(AlertState::Ok.as_str().to_owned());
    active.first_triggered_at = Set(None);
    active.last_sent_at = Set(None);
    active.last_recovered_at = Set(Some(now));
    active.consecutive_triggers = Set(0);
    active.last_detail = Set(None);
    active.updated_at = Set(now);
    active.update(&tx).await.map_err(|e| db_err(&e))?;

    tx.commit().await.map_err(|e| db_err(&e))?;
    Ok(Some(RecoveryClaim { previous, triggers_before_recovery }))
}

/// Best-effort rollback of a claimed transition if fan-out itself failed to
/// read the `notification` table. Only overwrites the row when its state and
/// `updated_at` still match our transition, so a concurrent update is never
/// clobbered.
async fn restore_snapshot(
    db: &DatabaseConnection,
    previous: &notification_throttle::Model,
    expected_state: AlertState,
    expected_updated_at: OffsetDateTime,
) {
    let Ok(tx) = db.begin().await else {
        return;
    };
    let pk = (previous.event.clone(), previous.resource_type.clone(), previous.resource_id.clone());
    let Ok(Some(current)) =
        notification_throttle::Entity::find_by_id(pk).lock(LockType::Update).one(&tx).await
    else {
        let _ = tx.rollback().await;
        return;
    };
    if current.state != expected_state.as_str() || current.updated_at != expected_updated_at {
        let _ = tx.rollback().await;
        return;
    }
    let mut active: notification_throttle::ActiveModel = current.into();
    active.state = Set(previous.state.clone());
    active.first_triggered_at = Set(previous.first_triggered_at);
    active.last_sent_at = Set(previous.last_sent_at);
    active.last_recovered_at = Set(previous.last_recovered_at);
    active.consecutive_triggers = Set(previous.consecutive_triggers);
    active.last_detail = Set(previous.last_detail.clone());
    active.updated_at = Set(previous.updated_at);
    if active.update(&tx).await.is_ok() {
        let _ = tx.commit().await;
    } else {
        let _ = tx.rollback().await;
    }
}

fn summarize_detail(message: &NotificationMessage) -> Option<String> {
    let text =
        if message.body.trim().is_empty() { message.title.trim() } else { message.body.trim() };
    if text.is_empty() {
        return None;
    }
    if text.len() <= MAX_DETAIL_LEN {
        return Some(text.to_owned());
    }
    let mut end = MAX_DETAIL_LEN;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(text[..end].to_owned())
}

fn db_err(err: &DbErr) -> NotificationError {
    NotificationError::config("throttle", format!("notification throttle database error: {err}"))
}
