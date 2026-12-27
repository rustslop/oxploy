//! Persistent alert history with state, resolution, inspection, and manual
//! close (NTF-029; P13.S04).

use std::collections::BTreeMap;

use oxploy_infra::db::entities::alert_history;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Set,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::NotificationError;
use crate::fanout::FanoutReport;
use crate::throttle::AlertKey;
use crate::types::{NotificationEvent, NotificationMessage};

/// Lifecycle state of a stored alert in history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertHistoryState {
    /// Alert is active and has not been resolved or closed.
    Open,
    /// Alert condition returned to normal (or non-actionable summary delivered).
    Resolved,
    /// Alert was explicitly closed by an operator.
    Closed,
}

impl AlertHistoryState {
    /// Canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::Closed => "closed",
        }
    }

    /// Parse a stored or query state string (`"open"`, `"resolved"`, `"closed"`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Some(Self::Open),
            "resolved" => Some(Self::Resolved),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

impl std::fmt::Display for AlertHistoryState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One persisted alert history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRecord {
    /// Unique alert identifier (ULID).
    pub id: String,
    /// Catalog event name (`NotificationEvent::as_str()`).
    pub event: String,
    /// Optional target resource kind (for example `"server"`, `"application"`).
    pub resource_type: Option<String>,
    /// Optional target resource identifier.
    pub resource_id: Option<String>,
    /// Message severity (`"info"`, `"warn"`, `"error"`).
    pub severity: String,
    /// Alert title.
    pub title: String,
    /// Alert body text.
    pub body: String,
    /// Structured key-value fields attached to the notification message.
    pub fields: BTreeMap<String, String>,
    /// Current lifecycle state (`open`, `resolved`, `closed`).
    pub state: AlertHistoryState,
    /// Short resolution reason (`"recovered"`, `"manual"`, `"delivered"`, etc.).
    pub resolution: Option<String>,
    /// Optional operator note supplied when closing the alert.
    pub resolution_note: Option<String>,
    /// Identifier of who resolved or closed the alert (user id/email or `"system"`).
    pub resolved_by: Option<String>,
    /// Number of channels subscribed/routed when this alert was dispatched.
    pub channels_subscribed: i32,
    /// Number of channels that accepted delivery.
    pub channels_delivered: i32,
    /// Number of firing observations folded into this alert record.
    pub occurrences: i32,
    /// When the alert was opened.
    pub opened_at: OffsetDateTime,
    /// When the alert was last observed firing.
    pub last_seen_at: OffsetDateTime,
    /// When the alert was resolved or closed, if no longer open.
    pub resolved_at: Option<OffsetDateTime>,
    /// Last database update timestamp.
    pub updated_at: OffsetDateTime,
}

impl From<alert_history::Model> for AlertRecord {
    fn from(row: alert_history::Model) -> Self {
        let fields = row.fields.as_ref().and_then(|v| v.as_object()).map_or_default(|obj| {
            obj.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned()))).collect()
        });
        Self {
            id: row.id,
            event: row.event,
            resource_type: row.resource_type,
            resource_id: row.resource_id,
            severity: row.severity,
            title: row.title,
            body: row.body,
            fields,
            state: AlertHistoryState::parse(&row.state).unwrap_or(AlertHistoryState::Open),
            resolution: row.resolution,
            resolution_note: row.resolution_note,
            resolved_by: row.resolved_by,
            channels_subscribed: row.channels_subscribed,
            channels_delivered: row.channels_delivered,
            occurrences: row.occurrences,
            opened_at: row.opened_at,
            last_seen_at: row.last_seen_at,
            resolved_at: row.resolved_at,
            updated_at: row.updated_at,
        }
    }
}

/// Filter and pagination parameters for [`list_alerts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertListFilter {
    /// Optional lifecycle state filter (`open`, `resolved`, `closed`).
    pub state: Option<AlertHistoryState>,
    /// Optional catalog event filter (`NotificationEvent::as_str()`).
    pub event: Option<String>,
    /// Optional severity filter (`info`, `warn`, `error`).
    pub severity: Option<String>,
    /// Optional resource kind filter.
    pub resource_type: Option<String>,
    /// Optional resource identifier filter.
    pub resource_id: Option<String>,
    /// 1-based page number.
    pub page: u64,
    /// Number of records per page (clamped to `1..=200`).
    pub per_page: u64,
}

impl Default for AlertListFilter {
    fn default() -> Self {
        Self {
            state: None,
            event: None,
            severity: None,
            resource_type: None,
            resource_id: None,
            page: 1,
            per_page: 50,
        }
    }
}

/// One page of alert history records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertHistoryPage {
    /// Alert records on this page, newest first.
    pub items: Vec<AlertRecord>,
    /// Total matching rows across all pages.
    pub total: u64,
    /// 1-based page number.
    pub page: u64,
    /// Effective page size.
    pub per_page: u64,
}

/// Record a new alert in history at the current UTC time.
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub async fn record_alert(
    db: &DatabaseConnection,
    event: NotificationEvent,
    resource_type: Option<&str>,
    resource_id: Option<&str>,
    message: &NotificationMessage,
    report: FanoutReport,
) -> Result<AlertRecord, NotificationError> {
    record_alert_at(
        db,
        event,
        resource_type,
        resource_id,
        message,
        report,
        AlertHistoryState::Open,
        None,
        None,
        OffsetDateTime::now_utc(),
    )
    .await
}

/// Deterministic-clock helper to insert one `alert_history` row.
#[allow(clippy::too_many_arguments)]
#[instrument(skip(db, message), fields(event = event.as_str(), state = state.as_str()))]
pub async fn record_alert_at(
    db: &DatabaseConnection,
    event: NotificationEvent,
    resource_type: Option<&str>,
    resource_id: Option<&str>,
    message: &NotificationMessage,
    report: FanoutReport,
    state: AlertHistoryState,
    resolution: Option<&str>,
    resolved_by: Option<&str>,
    now: OffsetDateTime,
) -> Result<AlertRecord, NotificationError> {
    let resolved_at = (state != AlertHistoryState::Open).then_some(now);
    let active = alert_history::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        event: Set(event.as_str().to_owned()),
        resource_type: Set(resource_type.map(str::to_owned)),
        resource_id: Set(resource_id.map(str::to_owned)),
        severity: Set(message.severity.as_str().to_owned()),
        title: Set(message.title.clone()),
        body: Set(message.body.clone()),
        fields: Set(fields_to_json(&message.fields)),
        state: Set(state.as_str().to_owned()),
        resolution: Set(resolution.map(str::to_owned)),
        resolution_note: Set(None),
        resolved_by: Set(resolved_by.map(str::to_owned)),
        channels_subscribed: Set(usize_to_i32(report.subscribed)),
        channels_delivered: Set(usize_to_i32(report.delivered)),
        occurrences: Set(1),
        opened_at: Set(now),
        last_seen_at: Set(now),
        resolved_at: Set(resolved_at),
        updated_at: Set(now),
    };
    let inserted = active.insert(db).await.map_err(|e| db_err(&e))?;
    Ok(AlertRecord::from(inserted))
}

/// Record a firing alert dispatched through `throttle`: folds into an existing
/// open alert for `key` on re-alert, or inserts a fresh open row when none is
/// currently open.
#[instrument(
    skip(db, message),
    fields(
        event = key.event.as_str(),
        resource_type = %key.resource_type,
        resource_id = %key.resource_id
    )
)]
pub async fn record_firing_alert(
    db: &DatabaseConnection,
    key: &AlertKey,
    message: &NotificationMessage,
    report: FanoutReport,
    now: OffsetDateTime,
) -> Result<AlertRecord, NotificationError> {
    if let Some(open) =
        find_latest_open_for_key(db, key.event.as_str(), &key.resource_type, &key.resource_id)
            .await?
    {
        let next_occurrences = open.occurrences.saturating_add(1);
        let mut active: alert_history::ActiveModel = open.into();
        active.severity = Set(message.severity.as_str().to_owned());
        active.title = Set(message.title.clone());
        active.body = Set(message.body.clone());
        active.fields = Set(fields_to_json(&message.fields));
        active.channels_subscribed = Set(usize_to_i32(report.subscribed));
        active.channels_delivered = Set(usize_to_i32(report.delivered));
        active.occurrences = Set(next_occurrences);
        active.last_seen_at = Set(now);
        active.updated_at = Set(now);
        let updated = active.update(db).await.map_err(|e| db_err(&e))?;
        return Ok(AlertRecord::from(updated));
    }

    record_alert_at(
        db,
        key.event,
        Some(&key.resource_type),
        Some(&key.resource_id),
        message,
        report,
        AlertHistoryState::Open,
        None,
        None,
        now,
    )
    .await
}

/// Increment `occurrences` and update `last_seen_at` on the currently open
/// alert for `key` when a repeated firing observation is suppressed by the
/// throttle.
#[instrument(
    skip(db, message),
    fields(
        event = key.event.as_str(),
        resource_type = %key.resource_type,
        resource_id = %key.resource_id
    )
)]
pub async fn bump_open_alert(
    db: &DatabaseConnection,
    key: &AlertKey,
    message: &NotificationMessage,
    now: OffsetDateTime,
) -> Result<Option<AlertRecord>, NotificationError> {
    let Some(open) =
        find_latest_open_for_key(db, key.event.as_str(), &key.resource_type, &key.resource_id)
            .await?
    else {
        return Ok(None);
    };
    let next_occurrences = open.occurrences.saturating_add(1);
    let mut active: alert_history::ActiveModel = open.into();
    active.body = Set(message.body.clone());
    active.occurrences = Set(next_occurrences);
    active.last_seen_at = Set(now);
    active.updated_at = Set(now);
    let updated = active.update(db).await.map_err(|e| db_err(&e))?;
    Ok(Some(AlertRecord::from(updated)))
}

/// Resolve every currently open alert matching `key` (for example on recovery).
#[instrument(
    skip(db),
    fields(
        event = key.event.as_str(),
        resource_type = %key.resource_type,
        resource_id = %key.resource_id
    )
)]
pub async fn resolve_open_alerts(
    db: &DatabaseConnection,
    key: &AlertKey,
    resolution: &str,
    resolved_by: Option<&str>,
    now: OffsetDateTime,
) -> Result<u64, NotificationError> {
    resolve_open_for_tuple(
        db,
        key.event.as_str(),
        Some(&key.resource_type),
        Some(&key.resource_id),
        resolution,
        resolved_by,
        now,
    )
    .await
}

/// Record a direct fan-out event in `alert_history`.
///
/// Infers `(resource_type, resource_id)` from `message.fields` where present.
/// Recovery messages (`fields["recovered"] == "true"`) resolve matching open
/// alerts; `WeeklyDigest` records as `resolved` (`"delivered"`); all other
/// alerts are recorded as `open` so operators can inspect and close them.
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub async fn record_fanout_event(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: &NotificationMessage,
    report: FanoutReport,
    now: OffsetDateTime,
) -> Result<AlertRecord, NotificationError> {
    let (resource_type, resource_id) = infer_resource(message);
    let is_recovery = message.fields.get("recovered").is_some_and(|v| v == "true");

    if is_recovery {
        let _ = resolve_open_for_tuple(
            db,
            event.as_str(),
            resource_type.as_deref(),
            resource_id.as_deref(),
            "recovered",
            Some("system"),
            now,
        )
        .await?;
        return record_alert_at(
            db,
            event,
            resource_type.as_deref(),
            resource_id.as_deref(),
            message,
            report,
            AlertHistoryState::Resolved,
            Some("recovered"),
            Some("system"),
            now,
        )
        .await;
    }

    if event == NotificationEvent::WeeklyDigest {
        return record_alert_at(
            db,
            event,
            resource_type.as_deref(),
            resource_id.as_deref(),
            message,
            report,
            AlertHistoryState::Resolved,
            Some("delivered"),
            Some("system"),
            now,
        )
        .await;
    }

    record_alert_at(
        db,
        event,
        resource_type.as_deref(),
        resource_id.as_deref(),
        message,
        report,
        AlertHistoryState::Open,
        None,
        None,
        now,
    )
    .await
}

/// List alert history entries matching `filter`, ordered newest first.
#[instrument(skip(db))]
pub async fn list_alerts(
    db: &DatabaseConnection,
    filter: &AlertListFilter,
) -> Result<AlertHistoryPage, NotificationError> {
    let page = filter.page.max(1);
    let per_page = filter.per_page.clamp(1, 200);

    let mut query = alert_history::Entity::find();
    if let Some(state) = filter.state {
        query = query.filter(alert_history::Column::State.eq(state.as_str()));
    }
    if let Some(ref event) = filter.event {
        query = query.filter(alert_history::Column::Event.eq(event));
    }
    if let Some(ref severity) = filter.severity {
        query = query.filter(alert_history::Column::Severity.eq(severity));
    }
    if let Some(ref resource_type) = filter.resource_type {
        query = query.filter(alert_history::Column::ResourceType.eq(resource_type));
    }
    if let Some(ref resource_id) = filter.resource_id {
        query = query.filter(alert_history::Column::ResourceId.eq(resource_id));
    }

    let total = query.clone().count(db).await.map_err(|e| db_err(&e))?;
    let rows = query
        .order_by_desc(alert_history::Column::OpenedAt)
        .order_by_desc(alert_history::Column::Id)
        .offset((page - 1).saturating_mul(per_page).min(i64::MAX.unsigned_abs()))
        .limit(per_page)
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    Ok(AlertHistoryPage {
        items: rows.into_iter().map(AlertRecord::from).collect(),
        total,
        page,
        per_page,
    })
}

/// Inspect a single alert history entry by ID.
#[instrument(skip(db))]
pub async fn get_alert(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<AlertRecord>, NotificationError> {
    let row = alert_history::Entity::find_by_id(id).one(db).await.map_err(|e| db_err(&e))?;
    Ok(row.map(AlertRecord::from))
}

/// Close an alert in history at the current UTC time.
///
/// Returns `Ok(None)` if no alert exists with `id`.
#[instrument(skip(db))]
pub async fn close_alert(
    db: &DatabaseConnection,
    id: &str,
    resolved_by: Option<&str>,
    note: Option<&str>,
) -> Result<Option<AlertRecord>, NotificationError> {
    close_alert_at(db, id, resolved_by, note, OffsetDateTime::now_utc()).await
}

/// Deterministic-clock variant of [`close_alert`].
#[instrument(skip(db))]
pub async fn close_alert_at(
    db: &DatabaseConnection,
    id: &str,
    resolved_by: Option<&str>,
    note: Option<&str>,
    now: OffsetDateTime,
) -> Result<Option<AlertRecord>, NotificationError> {
    let Some(existing) =
        alert_history::Entity::find_by_id(id).one(db).await.map_err(|e| db_err(&e))?
    else {
        return Ok(None);
    };

    let already_closed =
        AlertHistoryState::parse(&existing.state) == Some(AlertHistoryState::Closed);
    let resolved_at = if already_closed { existing.resolved_at.or(Some(now)) } else { Some(now) };
    let cleaned_note = note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existing.resolution_note.clone());
    let cleaned_actor = resolved_by
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existing.resolved_by.clone());

    let mut active: alert_history::ActiveModel = existing.into();
    active.state = Set(AlertHistoryState::Closed.as_str().to_owned());
    active.resolution = Set(Some("manual".to_owned()));
    active.resolution_note = Set(cleaned_note);
    active.resolved_by = Set(cleaned_actor);
    active.resolved_at = Set(resolved_at);
    active.updated_at = Set(now);

    let updated = active.update(db).await.map_err(|e| db_err(&e))?;
    Ok(Some(AlertRecord::from(updated)))
}

async fn find_latest_open_for_key(
    db: &DatabaseConnection,
    event: &str,
    resource_type: &str,
    resource_id: &str,
) -> Result<Option<alert_history::Model>, NotificationError> {
    alert_history::Entity::find()
        .filter(alert_history::Column::Event.eq(event))
        .filter(alert_history::Column::ResourceType.eq(resource_type))
        .filter(alert_history::Column::ResourceId.eq(resource_id))
        .filter(alert_history::Column::State.eq(AlertHistoryState::Open.as_str()))
        .order_by_desc(alert_history::Column::OpenedAt)
        .order_by_desc(alert_history::Column::Id)
        .one(db)
        .await
        .map_err(|e| db_err(&e))
}

async fn resolve_open_for_tuple(
    db: &DatabaseConnection,
    event: &str,
    resource_type: Option<&str>,
    resource_id: Option<&str>,
    resolution: &str,
    resolved_by: Option<&str>,
    now: OffsetDateTime,
) -> Result<u64, NotificationError> {
    let mut query = alert_history::Entity::find()
        .filter(alert_history::Column::Event.eq(event))
        .filter(alert_history::Column::State.eq(AlertHistoryState::Open.as_str()));

    match resource_type {
        Some(rt) => {
            query = query.filter(alert_history::Column::ResourceType.eq(rt));
        }
        None => {
            query = query.filter(alert_history::Column::ResourceType.is_null());
        }
    }
    match resource_id {
        Some(rid) => {
            query = query.filter(alert_history::Column::ResourceId.eq(rid));
        }
        None => {
            query = query.filter(alert_history::Column::ResourceId.is_null());
        }
    }

    let open_rows = query.all(db).await.map_err(|e| db_err(&e))?;
    let mut resolved_count = 0u64;
    for row in open_rows {
        let mut active: alert_history::ActiveModel = row.into();
        active.state = Set(AlertHistoryState::Resolved.as_str().to_owned());
        active.resolution = Set(Some(resolution.to_owned()));
        active.resolved_by = Set(resolved_by.map(str::to_owned));
        active.resolved_at = Set(Some(now));
        active.updated_at = Set(now);
        active.update(db).await.map_err(|e| db_err(&e))?;
        resolved_count += 1;
    }
    Ok(resolved_count)
}

fn infer_resource(message: &NotificationMessage) -> (Option<String>, Option<String>) {
    if let (Some(rt), Some(rid)) =
        (message.fields.get("resource_type"), message.fields.get("resource_id"))
        && !rt.trim().is_empty()
        && !rid.trim().is_empty()
    {
        return (Some(rt.clone()), Some(rid.clone()));
    }
    for (field, kind) in [
        ("server", "server"),
        ("app", "application"),
        ("destination", "destination"),
        ("domain", "domain"),
        ("schedule", "schedule"),
        ("token_name", "api_token"),
        ("resource", "resource"),
    ] {
        if let Some(val) = message.fields.get(field) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return (Some(kind.to_owned()), Some(trimmed.to_owned()));
            }
        }
    }
    (None, None)
}

fn fields_to_json(fields: &BTreeMap<String, String>) -> Option<serde_json::Value> {
    if fields.is_empty() {
        return None;
    }
    let map: serde_json::Map<String, serde_json::Value> =
        fields.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
    Some(serde_json::Value::Object(map))
}

fn usize_to_i32(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn db_err(err: &sea_orm::DbErr) -> NotificationError {
    NotificationError::database(format!("alert history database error: {err}"))
}
