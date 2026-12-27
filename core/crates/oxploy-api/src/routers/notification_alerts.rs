//! Alert history, event routing rules, coverage reporting, and weekly digest
//! endpoints (P13.S04; NTF-029, NTF-030, NTF-031).

#![allow(missing_docs, clippy::cast_possible_truncation)]

use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_notifications::{
    AlertHistoryState, AlertListFilter, AlertRecord, CreateRouteInput, DigestAlertsSummary,
    DigestBackupsSummary, DigestDeploymentsSummary, DigestServersSummary, DigestSettings,
    NotificationError, NotificationEvent, NotificationRouteRecord, RoutingCoverageReport, Severity,
    UpdateRouteInput, WeeklyDigest, alert_history, digest, routing,
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

fn map_notification_err(err: NotificationError) -> ApiError {
    match err {
        NotificationError::Validation(msg) => ApiError::BadRequest(msg),
        NotificationError::NotFound(msg) => ApiError::NotFound(msg),
        NotificationError::Conflict(msg) => ApiError::Conflict(msg),
        other => ApiError::Internal(other.to_string()),
    }
}

fn fmt_ts(ts: OffsetDateTime) -> String {
    ts.format(&Rfc3339).unwrap_or_default()
}

// ===========================================================================
// Alert history (NTF-029: list, inspect, close)
// ===========================================================================

/// Query parameters for `GET /notifications/alerts`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct AlertListQuery {
    pub state: Option<String>,
    pub event: Option<String>,
    pub severity: Option<String>,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

/// Wire representation of one alert history record.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AlertHistoryResponse {
    pub id: String,
    pub event: String,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub fields: BTreeMap<String, String>,
    pub state: String,
    pub resolution: Option<String>,
    pub resolution_note: Option<String>,
    pub resolved_by: Option<String>,
    pub channels_subscribed: i32,
    pub channels_delivered: i32,
    pub occurrences: i32,
    pub opened_at: String,
    pub last_seen_at: String,
    pub resolved_at: Option<String>,
    pub updated_at: String,
}

impl From<AlertRecord> for AlertHistoryResponse {
    fn from(r: AlertRecord) -> Self {
        Self {
            id: r.id,
            event: r.event,
            resource_type: r.resource_type,
            resource_id: r.resource_id,
            severity: r.severity,
            title: r.title,
            body: r.body,
            fields: r.fields,
            state: r.state.as_str().to_owned(),
            resolution: r.resolution,
            resolution_note: r.resolution_note,
            resolved_by: r.resolved_by,
            channels_subscribed: r.channels_subscribed,
            channels_delivered: r.channels_delivered,
            occurrences: r.occurrences,
            opened_at: fmt_ts(r.opened_at),
            last_seen_at: fmt_ts(r.last_seen_at),
            resolved_at: r.resolved_at.map(fmt_ts),
            updated_at: fmt_ts(r.updated_at),
        }
    }
}

/// Optional body for `POST /notifications/alerts/{id}/close`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseAlertRequest {
    #[serde(default)]
    pub note: Option<String>,
}

/// List persisted alerts, newest first, with optional filters (NTF-029).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/alerts",
    operation_id = "notification_alerts_list_alerts",
    tag = "notification_alerts",
    params(AlertListQuery),
    responses((status = OK, body = PaginatedResponse<AlertHistoryResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_alerts(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AlertListQuery>,
) -> Result<Json<PaginatedResponse<AlertHistoryResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;

    let parsed_state = match query.state.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let Some(st) = AlertHistoryState::parse(raw) else {
                return Err(ApiError::BadRequest(format!(
                    "invalid alert state '{raw}' (expected open, resolved, or closed)"
                )));
            };
            Some(st)
        }
        _ => None,
    };

    if let Some(ref ev) = query.event
        && !ev.trim().is_empty()
        && NotificationEvent::parse(ev).is_none()
    {
        return Err(ApiError::BadRequest(format!("unknown notification event '{ev}'")));
    }

    let parsed_severity = match query.severity.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let Some(sev) = Severity::parse(raw) else {
                return Err(ApiError::BadRequest(format!(
                    "invalid severity '{raw}' (expected info, warn, or error)"
                )));
            };
            Some(sev.as_str().to_owned())
        }
        _ => None,
    };

    let pagination = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let filter = AlertListFilter {
        state: parsed_state,
        event: query.event.filter(|s| !s.trim().is_empty()),
        severity: parsed_severity,
        resource_type: query.resource_type.filter(|s| !s.trim().is_empty()),
        resource_id: query.resource_id.filter(|s| !s.trim().is_empty()),
        page: pagination.page as u64,
        per_page: pagination.per_page as u64,
    };

    let page =
        alert_history::list_alerts(&state.db, &filter).await.map_err(map_notification_err)?;
    let items: Vec<AlertHistoryResponse> =
        page.items.into_iter().map(AlertHistoryResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &pagination, page.total as usize)))
}

/// Inspect a single alert history entry by ID (NTF-029).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/alerts/{id}",
    operation_id = "notification_alerts_get_alert",
    tag = "notification_alerts",
    params(("id" = String, Path)),
    responses((status = OK, body = AlertHistoryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_alert(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AlertHistoryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let alert = alert_history::get_alert(&state.db, &id)
        .await
        .map_err(map_notification_err)?
        .ok_or_else(|| ApiError::NotFound(format!("alert {id} not found")))?;
    Ok(Json(AlertHistoryResponse::from(alert)))
}

/// Close an alert in history (NTF-029).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/alerts/{id}/close",
    operation_id = "notification_alerts_close_alert",
    tag = "notification_alerts",
    params(("id" = String, Path)),
    responses((status = OK, body = AlertHistoryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn close_alert(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloseAlertRequest>>,
) -> Result<Json<AlertHistoryResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let req = body.map_or_default(|Json(b)| b);
    let actor = auth.user_id();
    let closed = alert_history::close_alert(&state.db, &id, Some(&actor), req.note.as_deref())
        .await
        .map_err(map_notification_err)?
        .ok_or_else(|| ApiError::NotFound(format!("alert {id} not found")))?;
    Ok(Json(AlertHistoryResponse::from(closed)))
}

// ===========================================================================
// Routing rules and coverage report (NTF-031)
// ===========================================================================

/// Wire representation of a notification routing rule.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct NotificationRouteResponse {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub match_all_events: bool,
    pub events: Vec<String>,
    pub min_severity: String,
    pub max_severity: String,
    pub channel_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<NotificationRouteRecord> for NotificationRouteResponse {
    fn from(r: NotificationRouteRecord) -> Self {
        Self {
            id: r.id,
            name: r.name,
            enabled: r.enabled,
            match_all_events: r.match_all_events,
            events: r.events,
            min_severity: r.min_severity.as_str().to_owned(),
            max_severity: r.max_severity.as_str().to_owned(),
            channel_ids: r.channel_ids,
            created_at: fmt_ts(r.created_at),
            updated_at: fmt_ts(r.updated_at),
        }
    }
}

/// Request body for `POST /notifications/routes`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateNotificationRouteRequest {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub match_all_events: bool,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub min_severity: Option<String>,
    #[serde(default)]
    pub max_severity: Option<String>,
    pub channel_ids: Vec<String>,
}

/// Request body for `PATCH /notifications/routes/{id}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateNotificationRouteRequest {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub match_all_events: Option<bool>,
    pub events: Option<Vec<String>>,
    pub min_severity: Option<String>,
    pub max_severity: Option<String>,
    pub channel_ids: Option<Vec<String>>,
}

const fn default_true() -> bool {
    true
}

fn parse_severity_field(field: &str, raw: &str) -> Result<Severity, ApiError> {
    Severity::parse(raw).ok_or_else(|| {
        ApiError::BadRequest(format!("invalid {field} '{raw}' (expected info, warn, or error)"))
    })
}

/// List all event routing rules (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/routes",
    operation_id = "notification_alerts_list_routes",
    tag = "notification_alerts",
    responses((status = OK, body = Vec<NotificationRouteResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_routes(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<NotificationRouteResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let routes = routing::list_routes(&state.db).await.map_err(map_notification_err)?;
    Ok(Json(routes.into_iter().map(NotificationRouteResponse::from).collect()))
}

/// Create an event routing rule (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/routes",
    operation_id = "notification_alerts_create_route",
    tag = "notification_alerts",
    request_body = CreateNotificationRouteRequest,
    responses((status = OK, body = NotificationRouteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_route(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNotificationRouteRequest>,
) -> Result<Json<NotificationRouteResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let min_severity = match body.min_severity.as_deref() {
        Some(raw) => parse_severity_field("min_severity", raw)?,
        None => Severity::Info,
    };
    let max_severity = match body.max_severity.as_deref() {
        Some(raw) => parse_severity_field("max_severity", raw)?,
        None => Severity::Error,
    };
    let created = routing::create_route(
        &state.db,
        CreateRouteInput {
            name: body.name,
            enabled: body.enabled,
            match_all_events: body.match_all_events,
            events: body.events,
            min_severity,
            max_severity,
            channel_ids: body.channel_ids,
        },
    )
    .await
    .map_err(map_notification_err)?;
    Ok(Json(NotificationRouteResponse::from(created)))
}

/// Get one event routing rule by ID (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/routes/{id}",
    operation_id = "notification_alerts_get_route",
    tag = "notification_alerts",
    params(("id" = String, Path)),
    responses((status = OK, body = NotificationRouteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_route(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NotificationRouteResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let route = routing::get_route(&state.db, &id)
        .await
        .map_err(map_notification_err)?
        .ok_or_else(|| ApiError::NotFound(format!("notification route {id} not found")))?;
    Ok(Json(NotificationRouteResponse::from(route)))
}

/// Update one event routing rule by ID (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/routes/{id}",
    operation_id = "notification_alerts_update_route",
    tag = "notification_alerts",
    params(("id" = String, Path)),
    request_body = UpdateNotificationRouteRequest,
    responses((status = OK, body = NotificationRouteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_route(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateNotificationRouteRequest>,
) -> Result<Json<NotificationRouteResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let min_severity = body
        .min_severity
        .as_deref()
        .map(|raw| parse_severity_field("min_severity", raw))
        .transpose()?;
    let max_severity = body
        .max_severity
        .as_deref()
        .map(|raw| parse_severity_field("max_severity", raw))
        .transpose()?;
    let updated = routing::update_route(
        &state.db,
        &id,
        UpdateRouteInput {
            name: body.name,
            enabled: body.enabled,
            match_all_events: body.match_all_events,
            events: body.events,
            min_severity,
            max_severity,
            channel_ids: body.channel_ids,
        },
    )
    .await
    .map_err(map_notification_err)?
    .ok_or_else(|| ApiError::NotFound(format!("notification route {id} not found")))?;
    Ok(Json(NotificationRouteResponse::from(updated)))
}

/// Delete an event routing rule by ID (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/notifications/routes/{id}",
    operation_id = "notification_alerts_delete_route",
    tag = "notification_alerts",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_route(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let deleted = routing::delete_route(&state.db, &id).await.map_err(map_notification_err)?;
    if !deleted {
        return Err(ApiError::NotFound(format!("notification route {id} not found")));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Routing coverage report listing every catalog event and any event that
/// reaches no configured channel (NTF-031).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/routing/coverage",
    operation_id = "notification_alerts_routing_coverage",
    tag = "notification_alerts",
    responses((status = OK, body = RoutingCoverageReport)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn routing_coverage(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<RoutingCoverageReport>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let report = routing::coverage_report(&state.db).await.map_err(map_notification_err)?;
    Ok(Json(report))
}

// ===========================================================================
// Weekly digest settings, preview, and manual trigger (NTF-030)
// ===========================================================================

/// Wire representation of weekly digest settings.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DigestSettingsResponse {
    pub id: String,
    pub enabled: bool,
    pub cron_expression: String,
    pub last_sent_at: Option<String>,
    pub last_window_start: Option<String>,
    pub last_window_end: Option<String>,
    pub updated_at: String,
}

impl From<DigestSettings> for DigestSettingsResponse {
    fn from(s: DigestSettings) -> Self {
        Self {
            id: s.id,
            enabled: s.enabled,
            cron_expression: s.cron_expression,
            last_sent_at: s.last_sent_at.map(fmt_ts),
            last_window_start: s.last_window_start.map(fmt_ts),
            last_window_end: s.last_window_end.map(fmt_ts),
            updated_at: fmt_ts(s.updated_at),
        }
    }
}

/// Request body for `PATCH /notifications/digest/settings`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateDigestSettingsRequest {
    pub enabled: Option<bool>,
    pub cron_expression: Option<String>,
}

/// Wire representation of an aggregated weekly digest.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WeeklyDigestResponse {
    pub window_start: String,
    pub window_end: String,
    pub deployments: DigestDeploymentsSummary,
    pub backups: DigestBackupsSummary,
    pub alerts: DigestAlertsSummary,
    pub servers: DigestServersSummary,
}

impl From<WeeklyDigest> for WeeklyDigestResponse {
    fn from(d: WeeklyDigest) -> Self {
        Self {
            window_start: fmt_ts(d.window_start),
            window_end: fmt_ts(d.window_end),
            deployments: d.deployments,
            backups: d.backups,
            alerts: d.alerts,
            servers: d.servers,
        }
    }
}

/// Response for `POST /notifications/digest/send`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DigestSendResponse {
    pub sent: bool,
    pub subscribed: usize,
    pub delivered: usize,
    pub digest: WeeklyDigestResponse,
}

/// Read weekly digest schedule settings (NTF-030).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/digest/settings",
    operation_id = "notification_alerts_get_digest_settings",
    tag = "notification_alerts",
    responses((status = OK, body = DigestSettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_digest_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<DigestSettingsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let settings = digest::get_or_init_settings(&state.db).await.map_err(map_notification_err)?;
    Ok(Json(DigestSettingsResponse::from(settings)))
}

/// Update weekly digest schedule settings and reschedule the live cron job
/// when the scheduler is running (NTF-030).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/digest/settings",
    operation_id = "notification_alerts_update_digest_settings",
    tag = "notification_alerts",
    request_body = UpdateDigestSettingsRequest,
    responses((status = OK, body = DigestSettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_digest_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateDigestSettingsRequest>,
) -> Result<Json<DigestSettingsResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let updated = digest::update_settings(&state.db, body.enabled, body.cron_expression.as_deref())
        .await
        .map_err(map_notification_err)?;

    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.reschedule_weekly_digest_cron().await
    {
        tracing::warn!(error = %e, "failed to reschedule weekly digest cron after settings update");
    }

    Ok(Json(DigestSettingsResponse::from(updated)))
}

/// Preview the trailing 7-day weekly digest without dispatching it (NTF-030).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/digest/preview",
    operation_id = "notification_alerts_preview_weekly_digest",
    tag = "notification_alerts",
    responses((status = OK, body = WeeklyDigestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview_weekly_digest(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WeeklyDigestResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let now = OffsetDateTime::now_utc();
    let summary = digest::build_weekly_digest(&state.db, now - Duration::days(7), now)
        .await
        .map_err(map_notification_err)?;
    Ok(Json(WeeklyDigestResponse::from(summary)))
}

/// Build and dispatch the weekly digest immediately to subscribed/routed
/// channels (NTF-030).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/digest/send",
    operation_id = "notification_alerts_send_weekly_digest_now",
    tag = "notification_alerts",
    responses((status = OK, body = DigestSendResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn send_weekly_digest_now(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<DigestSendResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let result = digest::send_weekly_digest(&state.db, true).await.map_err(map_notification_err)?;
    let summary = result
        .digest
        .ok_or_else(|| ApiError::Internal("forced weekly digest returned no summary".to_owned()))?;
    Ok(Json(DigestSendResponse {
        sent: result.report.delivered > 0,
        subscribed: result.report.subscribed,
        delivered: result.report.delivered,
        digest: WeeklyDigestResponse::from(summary),
    }))
}
