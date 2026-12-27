//! Event-to-channel routing rules and coverage reporting (NTF-031; P13.S04).
//!
//! Routing rules complement per-channel boolean event flags: an event reaches a
//! notification channel when either its boolean flag is enabled on the channel
//! or at least one enabled routing rule matches the event and severity and
//! assigns that channel. [`coverage_report`] reports every catalog event and
//! lists events that currently reach no channel.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use oxploy_infra::db::entities::{notification, notification_route, notification_route_channel};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;
use utoipa::ToSchema;

use crate::error::NotificationError;
use crate::fanout::event_enabled;
use crate::types::{NotificationEvent, Severity};

const MAX_ROUTE_NAME_LEN: usize = 120;

/// One persisted notification routing rule with its assigned channel IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRouteRecord {
    /// Unique route ID (ULID).
    pub id: String,
    /// Human-readable route name (unique).
    pub name: String,
    /// Whether this route participates in live dispatch and coverage.
    pub enabled: bool,
    /// When `true`, matches every event in [`NotificationEvent::ALL`].
    pub match_all_events: bool,
    /// Explicit catalog event names matched when `match_all_events` is `false`.
    pub events: Vec<String>,
    /// Lowest severity matched (inclusive).
    pub min_severity: Severity,
    /// Highest severity matched (inclusive).
    pub max_severity: Severity,
    /// Assigned notification channel IDs (`notification.notificationId`).
    pub channel_ids: Vec<String>,
    /// Creation timestamp.
    pub created_at: OffsetDateTime,
    /// Last update timestamp.
    pub updated_at: OffsetDateTime,
}

/// Input for creating a new notification routing rule.
#[derive(Debug, Clone)]
pub struct CreateRouteInput {
    /// Human-readable route name.
    pub name: String,
    /// Whether the route starts enabled.
    pub enabled: bool,
    /// Match every catalog event regardless of `events`.
    pub match_all_events: bool,
    /// Specific catalog event names (`NotificationEvent::as_str()`).
    pub events: Vec<String>,
    /// Minimum severity (inclusive).
    pub min_severity: Severity,
    /// Maximum severity (inclusive).
    pub max_severity: Severity,
    /// Notification channel IDs to route matched events to.
    pub channel_ids: Vec<String>,
}

/// Input for updating an existing notification routing rule.
#[derive(Debug, Clone, Default)]
pub struct UpdateRouteInput {
    /// Optional replacement name.
    pub name: Option<String>,
    /// Optional replacement enabled flag.
    pub enabled: Option<bool>,
    /// Optional replacement wildcard event flag.
    pub match_all_events: Option<bool>,
    /// Optional replacement event list.
    pub events: Option<Vec<String>>,
    /// Optional replacement minimum severity.
    pub min_severity: Option<Severity>,
    /// Optional replacement maximum severity.
    pub max_severity: Option<Severity>,
    /// Optional replacement channel ID list.
    pub channel_ids: Option<Vec<String>>,
}

/// Routing coverage status for one catalog event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventRoutingCoverage {
    /// Canonical event name (`NotificationEvent::as_str()`).
    pub event: String,
    /// Human-readable event label.
    pub label: String,
    /// `true` when at least one configured channel receives this event.
    pub routed: bool,
    /// Deduplicated IDs of all channels that receive this event (via flags or routes).
    pub channel_ids: Vec<String>,
    /// Channel IDs subscribed via their per-channel boolean event flag.
    pub flag_channel_ids: Vec<String>,
    /// Enabled routing rule IDs that cover this event and assign >= 1 channel.
    pub route_ids: Vec<String>,
}

/// Summary report of routing coverage across the entire event catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RoutingCoverageReport {
    /// Total number of events in the catalog (`NotificationEvent::ALL.len()`).
    pub total_events: usize,
    /// Count of catalog events that reach at least one configured channel.
    pub routed_count: usize,
    /// Count of catalog events that currently reach no channel.
    pub unrouted_count: usize,
    /// Canonical names of catalog events that currently reach no channel.
    pub unrouted_events: Vec<String>,
    /// Whether any notification channel exists at all.
    pub any_channel_configured: bool,
    /// Per-event breakdown in catalog order.
    pub events: Vec<EventRoutingCoverage>,
}

/// Returns `true` when `severity` falls within `[min_severity, max_severity]`.
#[must_use]
pub const fn severity_in_range(
    severity: Severity,
    min_severity: Severity,
    max_severity: Severity,
) -> bool {
    severity.rank() >= min_severity.rank() && severity.rank() <= max_severity.rank()
}

/// List all notification routing rules ordered by name and ID.
#[instrument(skip(db))]
pub async fn list_routes(
    db: &DatabaseConnection,
) -> Result<Vec<NotificationRouteRecord>, NotificationError> {
    let routes = notification_route::Entity::find()
        .order_by_asc(notification_route::Column::Name)
        .order_by_asc(notification_route::Column::Id)
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let links = notification_route_channel::Entity::find()
        .order_by_asc(notification_route_channel::Column::NotificationId)
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let mut by_route: HashMap<String, Vec<String>> = HashMap::new();
    for link in links {
        by_route.entry(link.route_id).or_default().push(link.notification_id);
    }

    Ok(routes
        .into_iter()
        .map(|row| {
            let channels = by_route.remove(&row.id).unwrap_or_default();
            route_record_from_row(row, channels)
        })
        .collect())
}

/// Fetch one routing rule by ID.
#[instrument(skip(db))]
pub async fn get_route(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<NotificationRouteRecord>, NotificationError> {
    let Some(row) =
        notification_route::Entity::find_by_id(id).one(db).await.map_err(|e| db_err(&e))?
    else {
        return Ok(None);
    };
    let links = notification_route_channel::Entity::find()
        .filter(notification_route_channel::Column::RouteId.eq(&row.id))
        .order_by_asc(notification_route_channel::Column::NotificationId)
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;
    let channel_ids = links.into_iter().map(|l| l.notification_id).collect();
    Ok(Some(route_record_from_row(row, channel_ids)))
}

/// Create a new notification routing rule and attach its target channels.
#[instrument(skip(db, input))]
pub async fn create_route(
    db: &DatabaseConnection,
    input: CreateRouteInput,
) -> Result<NotificationRouteRecord, NotificationError> {
    let name = normalize_name(&input.name)?;
    let events = normalize_events(input.match_all_events, &input.events)?;
    validate_severity_range(input.min_severity, input.max_severity)?;
    let channel_ids = normalize_channel_ids(&input.channel_ids)?;
    verify_channels_exist(db, &channel_ids).await?;

    let existing = notification_route::Entity::find()
        .filter(notification_route::Column::Name.eq(&name))
        .one(db)
        .await
        .map_err(|e| db_err(&e))?;
    if existing.is_some() {
        return Err(NotificationError::conflict(format!(
            "notification route named '{name}' already exists"
        )));
    }

    let now = OffsetDateTime::now_utc();
    let route_id = ulid::Ulid::new().to_string();
    let tx = db.begin().await.map_err(|e| db_err(&e))?;

    let row = notification_route::ActiveModel {
        id: Set(route_id.clone()),
        name: Set(name),
        enabled: Set(input.enabled),
        match_all_events: Set(input.match_all_events),
        events: Set(events_to_json(&events)),
        min_severity: Set(input.min_severity.as_str().to_owned()),
        max_severity: Set(input.max_severity.as_str().to_owned()),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&tx)
    .await
    .map_err(|e| map_unique_or_db_err(&e))?;

    for channel_id in &channel_ids {
        notification_route_channel::ActiveModel {
            route_id: Set(route_id.clone()),
            notification_id: Set(channel_id.clone()),
            created_at: Set(now),
        }
        .insert(&tx)
        .await
        .map_err(|e| db_err(&e))?;
    }

    tx.commit().await.map_err(|e| db_err(&e))?;
    Ok(route_record_from_row(row, channel_ids))
}

/// Update an existing notification routing rule. Returns `Ok(None)` if no route
/// exists with `id`.
#[instrument(skip(db, input))]
pub async fn update_route(
    db: &DatabaseConnection,
    id: &str,
    input: UpdateRouteInput,
) -> Result<Option<NotificationRouteRecord>, NotificationError> {
    let Some(existing) =
        notification_route::Entity::find_by_id(id).one(db).await.map_err(|e| db_err(&e))?
    else {
        return Ok(None);
    };

    let next_name = match input.name {
        Some(raw) => normalize_name(&raw)?,
        None => existing.name.clone(),
    };
    if next_name != existing.name {
        let clash = notification_route::Entity::find()
            .filter(notification_route::Column::Name.eq(&next_name))
            .one(db)
            .await
            .map_err(|e| db_err(&e))?;
        if clash.is_some() {
            return Err(NotificationError::conflict(format!(
                "notification route named '{next_name}' already exists"
            )));
        }
    }

    let next_enabled = input.enabled.unwrap_or(existing.enabled);
    let next_match_all = input.match_all_events.unwrap_or(existing.match_all_events);
    let current_events = parse_events_json(&existing.events);
    let next_events = match input.events {
        Some(raw) => normalize_events(next_match_all, &raw)?,
        None => normalize_events(next_match_all, &current_events)?,
    };

    let current_min = Severity::parse(&existing.min_severity).unwrap_or(Severity::Info);
    let current_max = Severity::parse(&existing.max_severity).unwrap_or(Severity::Error);
    let next_min = input.min_severity.unwrap_or(current_min);
    let next_max = input.max_severity.unwrap_or(current_max);
    validate_severity_range(next_min, next_max)?;

    let next_channels = match input.channel_ids {
        Some(raw) => {
            let ids = normalize_channel_ids(&raw)?;
            verify_channels_exist(db, &ids).await?;
            Some(ids)
        }
        None => None,
    };

    let now = OffsetDateTime::now_utc();
    let tx = db.begin().await.map_err(|e| db_err(&e))?;

    let mut active: notification_route::ActiveModel = existing.into();
    active.name = Set(next_name);
    active.enabled = Set(next_enabled);
    active.match_all_events = Set(next_match_all);
    active.events = Set(events_to_json(&next_events));
    active.min_severity = Set(next_min.as_str().to_owned());
    active.max_severity = Set(next_max.as_str().to_owned());
    active.updated_at = Set(now);
    let updated = active.update(&tx).await.map_err(|e| map_unique_or_db_err(&e))?;

    let final_channels = if let Some(ids) = next_channels {
        notification_route_channel::Entity::delete_many()
            .filter(notification_route_channel::Column::RouteId.eq(id))
            .exec(&tx)
            .await
            .map_err(|e| db_err(&e))?;
        for channel_id in &ids {
            notification_route_channel::ActiveModel {
                route_id: Set(id.to_owned()),
                notification_id: Set(channel_id.clone()),
                created_at: Set(now),
            }
            .insert(&tx)
            .await
            .map_err(|e| db_err(&e))?;
        }
        ids
    } else {
        notification_route_channel::Entity::find()
            .filter(notification_route_channel::Column::RouteId.eq(id))
            .order_by_asc(notification_route_channel::Column::NotificationId)
            .all(&tx)
            .await
            .map_err(|e| db_err(&e))?
            .into_iter()
            .map(|l| l.notification_id)
            .collect()
    };

    tx.commit().await.map_err(|e| db_err(&e))?;
    Ok(Some(route_record_from_row(updated, final_channels)))
}

/// Delete a notification routing rule by ID. Returns `true` when deleted.
#[instrument(skip(db))]
pub async fn delete_route(db: &DatabaseConnection, id: &str) -> Result<bool, NotificationError> {
    let res =
        notification_route::Entity::delete_by_id(id).exec(db).await.map_err(|e| db_err(&e))?;
    Ok(res.rows_affected > 0)
}

/// Resolve every configured notification channel that should receive `event` at
/// `severity`, combining per-channel boolean flags and enabled routing rules
/// without duplicates.
#[instrument(skip(db), fields(event = event.as_str(), severity = severity.as_str()))]
pub async fn resolve_target_channels(
    db: &DatabaseConnection,
    event: NotificationEvent,
    severity: Severity,
) -> Result<Vec<notification::Model>, NotificationError> {
    let channels = notification::Entity::find().all(db).await.map_err(|e| {
        NotificationError::config("notification", format!("failed to load channels: {e}"))
    })?;
    if channels.is_empty() {
        return Ok(Vec::new());
    }

    let enabled_routes = notification_route::Entity::find()
        .filter(notification_route::Column::Enabled.eq(true))
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let matching_route_ids: Vec<String> = enabled_routes
        .iter()
        .filter(|route| route_matches_event_and_severity(route, event, severity))
        .map(|route| route.id.clone())
        .collect();

    let routed_channel_ids: HashSet<String> = if matching_route_ids.is_empty() {
        HashSet::new()
    } else {
        notification_route_channel::Entity::find()
            .filter(notification_route_channel::Column::RouteId.is_in(matching_route_ids))
            .all(db)
            .await
            .map_err(|e| db_err(&e))?
            .into_iter()
            .map(|link| link.notification_id)
            .collect()
    };

    let targets = channels
        .into_iter()
        .filter(|n| event_enabled(n, event) || routed_channel_ids.contains(&n.notification_id))
        .collect();

    Ok(targets)
}

/// Compute a routing coverage report across every event in the catalog
/// (NTF-031), listing events that reach no configured channel.
#[instrument(skip(db))]
pub async fn coverage_report(
    db: &DatabaseConnection,
) -> Result<RoutingCoverageReport, NotificationError> {
    let channels = notification::Entity::find().all(db).await.map_err(|e| db_err(&e))?;
    let any_channel_configured = !channels.is_empty();
    let existing_channel_ids: HashSet<String> =
        channels.iter().map(|c| c.notification_id.clone()).collect();

    let enabled_routes = notification_route::Entity::find()
        .filter(notification_route::Column::Enabled.eq(true))
        .order_by_asc(notification_route::Column::Name)
        .order_by_asc(notification_route::Column::Id)
        .all(db)
        .await
        .map_err(|e| db_err(&e))?;

    let route_links = if enabled_routes.is_empty() {
        Vec::new()
    } else {
        let ids: Vec<String> = enabled_routes.iter().map(|r| r.id.clone()).collect();
        notification_route_channel::Entity::find()
            .filter(notification_route_channel::Column::RouteId.is_in(ids))
            .all(db)
            .await
            .map_err(|e| db_err(&e))?
    };

    let mut channels_by_route: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for link in route_links {
        if existing_channel_ids.contains(&link.notification_id) {
            channels_by_route.entry(link.route_id).or_default().push(link.notification_id);
        }
    }

    let mut events = Vec::with_capacity(NotificationEvent::ALL.len());
    let mut unrouted_events = Vec::new();

    for event in NotificationEvent::ALL {
        let mut flag_channels = BTreeSet::new();
        for ch in &channels {
            if event_enabled(ch, event) {
                flag_channels.insert(ch.notification_id.clone());
            }
        }

        let mut all_channels = flag_channels.clone();
        let mut route_ids = Vec::new();
        for route in &enabled_routes {
            if !route_matches_event(route, event) {
                continue;
            }
            if let Some(linked) = channels_by_route.get(&route.id)
                && !linked.is_empty()
            {
                route_ids.push(route.id.clone());
                for ch_id in linked {
                    all_channels.insert(ch_id.clone());
                }
            }
        }

        let routed = !all_channels.is_empty();
        if !routed {
            unrouted_events.push(event.as_str().to_owned());
        }

        events.push(EventRoutingCoverage {
            event: event.as_str().to_owned(),
            label: event.label().to_owned(),
            routed,
            channel_ids: all_channels.into_iter().collect(),
            flag_channel_ids: flag_channels.into_iter().collect(),
            route_ids,
        });
    }

    let total_events = events.len();
    let unrouted_count = unrouted_events.len();
    let routed_count = total_events.saturating_sub(unrouted_count);

    Ok(RoutingCoverageReport {
        total_events,
        routed_count,
        unrouted_count,
        unrouted_events,
        any_channel_configured,
        events,
    })
}

fn route_matches_event(route: &notification_route::Model, event: NotificationEvent) -> bool {
    if route.match_all_events {
        return event != NotificationEvent::SecurityAlert;
    }
    parse_events_json(&route.events).iter().any(|name| name == event.as_str())
}

fn route_matches_event_and_severity(
    route: &notification_route::Model,
    event: NotificationEvent,
    severity: Severity,
) -> bool {
    if !route_matches_event(route, event) {
        return false;
    }
    let min_sev = Severity::parse(&route.min_severity).unwrap_or(Severity::Info);
    let max_sev = Severity::parse(&route.max_severity).unwrap_or(Severity::Error);
    severity_in_range(severity, min_sev, max_sev)
}

fn route_record_from_row(
    row: notification_route::Model,
    channel_ids: Vec<String>,
) -> NotificationRouteRecord {
    NotificationRouteRecord {
        id: row.id,
        name: row.name,
        enabled: row.enabled,
        match_all_events: row.match_all_events,
        events: parse_events_json(&row.events),
        min_severity: Severity::parse(&row.min_severity).unwrap_or(Severity::Info),
        max_severity: Severity::parse(&row.max_severity).unwrap_or(Severity::Error),
        channel_ids,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn normalize_name(raw: &str) -> Result<String, NotificationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NotificationError::validation("route name must not be empty"));
    }
    if trimmed.chars().count() > MAX_ROUTE_NAME_LEN {
        return Err(NotificationError::validation(format!(
            "route name exceeds {MAX_ROUTE_NAME_LEN} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

fn normalize_events(
    match_all_events: bool,
    raw: &[String],
) -> Result<Vec<String>, NotificationError> {
    if match_all_events {
        return Ok(Vec::new());
    }
    let mut set = BTreeSet::new();
    for name in raw {
        let trimmed = name.trim();
        let Some(event) = NotificationEvent::parse(trimmed) else {
            return Err(NotificationError::validation(format!(
                "unknown notification event '{trimmed}'"
            )));
        };
        set.insert(event.as_str().to_owned());
    }
    if set.is_empty() {
        return Err(NotificationError::validation(
            "route must specify at least one event or set match_all_events to true",
        ));
    }
    Ok(set.into_iter().collect())
}

fn validate_severity_range(
    min_severity: Severity,
    max_severity: Severity,
) -> Result<(), NotificationError> {
    if min_severity.rank() > max_severity.rank() {
        return Err(NotificationError::validation(format!(
            "min_severity '{}' must not be higher than max_severity '{}'",
            min_severity.as_str(),
            max_severity.as_str()
        )));
    }
    Ok(())
}

fn normalize_channel_ids(raw: &[String]) -> Result<Vec<String>, NotificationError> {
    let mut set = BTreeSet::new();
    for id in raw {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            set.insert(trimmed.to_owned());
        }
    }
    if set.is_empty() {
        return Err(NotificationError::validation("route must assign at least one channel_id"));
    }
    Ok(set.into_iter().collect())
}

async fn verify_channels_exist(
    db: &DatabaseConnection,
    channel_ids: &[String],
) -> Result<(), NotificationError> {
    let found: HashSet<String> = notification::Entity::find()
        .filter(notification::Column::NotificationId.is_in(channel_ids.iter().cloned()))
        .all(db)
        .await
        .map_err(|e| db_err(&e))?
        .into_iter()
        .map(|n| n.notification_id)
        .collect();

    for id in channel_ids {
        if !found.contains(id) {
            return Err(NotificationError::not_found(format!(
                "notification channel '{id}' not found"
            )));
        }
    }
    Ok(())
}

fn events_to_json(events: &[String]) -> serde_json::Value {
    serde_json::Value::Array(events.iter().map(|s| serde_json::Value::String(s.clone())).collect())
}

fn parse_events_json(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .map_or_default(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
}

fn map_unique_or_db_err(err: &sea_orm::DbErr) -> NotificationError {
    let msg = err.to_string();
    if msg.contains("duplicate key") || msg.contains("unique") {
        NotificationError::conflict("a notification route with that name already exists")
    } else {
        db_err(err)
    }
}

fn db_err(err: &sea_orm::DbErr) -> NotificationError {
    NotificationError::database(format!("notification routing database error: {err}"))
}
