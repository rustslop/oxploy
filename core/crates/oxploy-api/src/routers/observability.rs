//! Application observability (P23).
//!
//! Per-project settings and keys, the trace/metrics/log explorers, error
//! groups, web analytics, session replay, uptime and cron monitors,
//! alarms, status pages, revenue and request analytics.
//!
//! Management routes are session/token authenticated and scoped to a
//! project the caller can access, following the project handlers. Public
//! ingest routes live in [`super::observability_ingest`] and authenticate
//! with the per-project ingest key instead of a session: an unmodified
//! OpenTelemetry SDK, Sentry SDK, analytics script or agent sends there.
//! Collection is off until a project turns it on here (privacy rule of
//! the plan), visitor addresses are hashed by default, and session
//! replay input is masked before storage, not merely in the player.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use oxploy_domain::observability as obs;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    alarm, analytics_event, cron_monitor, error_alert_rule, error_event, error_group,
    obs_dashboard, obs_request_log, obs_settings, otel_log, otel_metric, otel_span, project,
    revenue_event, session_replay, status_incident, status_page, traffic_rollup, uptime_monitor,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, ModelTrait, QueryFilter, QueryOrder, QuerySelect,
    Set,
};
use serde::Deserialize;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use tracing::instrument;
use ulid::Ulid;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

fn new_id() -> String {
    Ulid::new().to_string()
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn ts(value: OffsetDateTime) -> String {
    value.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// A count as an f64 through u32 (counts here are far below u32::MAX in
/// practice; the fold saturates instead of wrapping or losing the lint).
fn f64_of(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

fn ts_opt(value: Option<OffsetDateTime>) -> Value {
    value.map_or(Value::Null, |v| Value::String(ts(v)))
}

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

/// The project a caller may work on, or its 404/403: permission first,
/// then existence, organization match and resource scope, so another
/// organization's project reads as absent.
pub(crate) async fn project_for(
    auth: &AuthUser,
    state: &AppState,
    project_id: &str,
    action: Action,
) -> Result<project::Model, ApiError> {
    auth.require_permission(action, ResourceType::Project)?;
    let row = project::Entity::find_by_id(project_id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("project not found".to_owned()))?;
    auth.require_org_match(&row.organization_id, "project")?;
    if !auth.can_access_project(project_id) {
        return Err(ApiError::NotFound("project not found".to_owned()));
    }
    Ok(row)
}

/// The settings row of a project, where one was made.
pub(crate) async fn settings_for_project(
    state: &AppState,
    project_id: &str,
) -> Result<Option<obs_settings::Model>, ApiError> {
    Ok(obs_settings::Entity::find()
        .filter(obs_settings::Column::ProjectId.eq(project_id.to_owned()))
        .one(&state.db)
        .await?)
}

/// The project's settings row, made disabled with a fresh ingest key
/// where none exists yet. The plaintext key is handed back only on the
/// request that made (or rotated) it; afterwards only its hash is kept.
pub(crate) async fn get_or_create_settings(
    state: &AppState,
    proj: &project::Model,
) -> Result<(obs_settings::Model, Option<String>), ApiError> {
    if let Some(row) = settings_for_project(state, &proj.project_id).await? {
        return Ok((row, None));
    }
    let key = obs::new_ingest_key();
    let at = now();
    let row = obs_settings::ActiveModel {
        id: Set(new_id()),
        project_id: Set(proj.project_id.clone()),
        organization_id: Set(proj.organization_id.clone()),
        enabled: Set(false),
        otel_enabled: Set(false),
        analytics_enabled: Set(false),
        error_tracking_enabled: Set(false),
        replay_enabled: Set(false),
        revenue_enabled: Set(false),
        log_search_enabled: Set(false),
        ingest_key_hash: Set(obs::sha256_hex(&key)),
        revenue_secret_hash: Set(None),
        revenue_provider: Set("stripe".to_owned()),
        monthly_budget_bytes: Set(100 * 1024 * 1024),
        ingest_bytes_month: Set(0),
        dropped_events: Set(0),
        retention_days: Set(30),
        replay_retention_days: Set(7),
        mask_replay: Set(true),
        hash_ips: Set(true),
        filter_bots: Set(true),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok((row, Some(key)))
}

/// Settings as a response: never the ingest key hash, and the plaintext
/// key only where this request created or rotated it.
pub(crate) fn settings_view(row: &obs_settings::Model, fresh_key: Option<&str>) -> Value {
    json!({
        "id": row.id,
        "project_id": row.project_id,
        "organization_id": row.organization_id,
        "enabled": row.enabled,
        "otel_enabled": row.otel_enabled,
        "analytics_enabled": row.analytics_enabled,
        "error_tracking_enabled": row.error_tracking_enabled,
        "replay_enabled": row.replay_enabled,
        "revenue_enabled": row.revenue_enabled,
        "log_search_enabled": row.log_search_enabled,
        "ingest_key": fresh_key,
        "revenue_secret_set": row.revenue_secret_hash.is_some(),
        "revenue_provider": row.revenue_provider,
        "monthly_budget_bytes": row.monthly_budget_bytes,
        "ingest_bytes_month": row.ingest_bytes_month,
        "dropped_events": row.dropped_events,
        "retention_days": row.retention_days,
        "replay_retention_days": row.replay_retention_days,
        "mask_replay": row.mask_replay,
        "hash_ips": row.hash_ips,
        "filter_bots": row.filter_bots,
        "created_at": ts(row.created_at),
        "updated_at": ts(row.updated_at),
    })
}

/// Require the settings row of a project for a management read: made on
/// first use, so a project with nothing turned on still answers.
async fn require_settings(
    state: &AppState,
    proj: &project::Model,
) -> Result<obs_settings::Model, ApiError> {
    Ok(get_or_create_settings(state, proj).await?.0)
}

/// Authenticate an ingest request by the project's ingest key, however
/// the sender carries it: `Authorization: Bearer`, `X-Oxploy-Key`,
/// `X-Api-Key`, the `sentry_key=` of a Sentry `X-Sentry-Auth` header, or
/// a `key` a browser script puts in the query or body (a beacon cannot
/// set headers).
pub(crate) async fn authenticate_ingest(
    state: &AppState,
    settings_id: &str,
    headers: &HeaderMap,
    extra_key: Option<&str>,
) -> Result<obs_settings::Model, ApiError> {
    let row = obs_settings::Entity::find_by_id(settings_id.to_owned())
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let mut candidates: Vec<String> = Vec::new();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    if let Some(auth) = header("authorization")
        && let Some(key) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer "))
    {
        candidates.push(key.trim().to_owned());
    }
    for name in ["x-oxploy-key", "x-api-key"] {
        if let Some(v) = header(name) {
            candidates.push(v);
        }
    }
    if let Some(sentry) = header("x-sentry-auth") {
        for part in sentry.split(',') {
            let part = part.trim();
            if let Some(at) = part.find("sentry_key=") {
                candidates.push(part[at + "sentry_key=".len()..].trim().to_owned());
            }
        }
    }
    if let Some(key) = extra_key.filter(|k| !k.is_empty()) {
        candidates.push(key.to_owned());
    }
    let ok = candidates.iter().any(|c| obs::sha256_hex(c) == row.ingest_key_hash);
    if ok { Ok(row) } else { Err(ApiError::Unauthorized) }
}

/// Charge one ingest against the project's monthly byte budget, refusing
/// (429, counted as dropped) once over it, and refusing (403) a signal
/// the project has not turned on. Never fails the panel: a refusal is a
/// clean problem response the sender can retry or drop.
pub(crate) async fn charge_budget(
    state: &AppState,
    row: &obs_settings::Model,
    bytes: u64,
    signal_enabled: bool,
) -> Result<obs_settings::Model, ApiError> {
    if !row.enabled || !signal_enabled {
        return Err(ApiError::Forbidden(
            "observability ingest is not enabled for this project".to_owned(),
        ));
    }
    let incoming = i64::try_from(bytes).unwrap_or(i64::MAX);
    let mut active: obs_settings::ActiveModel = row.clone().into();
    if !obs::within_budget(row.ingest_bytes_month, row.monthly_budget_bytes, incoming) {
        active.dropped_events = Set(row.dropped_events + 1);
        active.updated_at = Set(now());
        let _ = active.update(&state.db).await;
        return Err(ApiError::TooManyRequests(
            "observability ingest budget exceeded for this month".to_owned(),
        ));
    }
    active.ingest_bytes_month = Set(row.ingest_bytes_month.saturating_add(incoming));
    active.updated_at = Set(now());
    Ok(active.update(&state.db).await?)
}

/// The visitor address as the nearest proxy names it, for hashing.
pub(crate) fn client_ip(headers: &HeaderMap) -> String {
    for name in ["x-forwarded-for", "x-real-ip"] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let first = v.split(',').next().unwrap_or_default().trim();
            if !first.is_empty() {
                return first.to_owned();
            }
        }
    }
    String::from("unknown")
}

pub(crate) fn attrs_value(attrs: &obs::Attrs) -> Value {
    let mut map = serde_json::Map::new();
    for (k, v) in attrs {
        map.insert(k.clone(), v.clone());
    }
    Value::Object(map)
}

fn span_view(row: &otel_span::Model) -> Value {
    let genai = obs::genai_info(&obs::attrs_from_value(&row.attributes));
    json!({
        "id": row.id, "trace_id": row.trace_id, "span_id": row.span_id,
        "parent_span_id": row.parent_span_id, "name": row.name, "kind": row.kind,
        "service_name": row.service_name, "start_unix_nano": row.start_unix_nano,
        "end_unix_nano": row.end_unix_nano, "duration_ns": row.duration_ns,
        "status_code": row.status_code, "is_genai": row.is_genai,
        "genai_model": genai.as_ref().and_then(|g| g.model.clone()),
        "genai_input_tokens": genai.as_ref().and_then(|g| g.input_tokens),
        "genai_output_tokens": genai.as_ref().and_then(|g| g.output_tokens),
        "genai_total_tokens": genai.as_ref().and_then(|g| g.total_tokens),
        "genai_cost": genai.as_ref().and_then(|g| g.cost),
        "attributes": row.attributes, "ingested_at": ts(row.ingested_at),
    })
}

fn log_view(row: &otel_log::Model) -> Value {
    json!({
        "id": row.id, "timestamp_unix_nano": row.timestamp_unix_nano,
        "severity_number": row.severity_number, "severity_text": row.severity_text,
        "body": row.body, "service_name": row.service_name,
        "trace_id": row.trace_id, "span_id": row.span_id,
        "attributes": row.attributes, "ingested_at": ts(row.ingested_at),
    })
}

/// `GET /projects/{id}/observability`: the project's settings, making a
/// disabled row with a fresh key where none exists (the key is returned
/// this once).
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability", operation_id = "observability_get_settings", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let (row, fresh) = get_or_create_settings(&state, &proj).await?;
    Ok(Json(settings_view(&row, fresh.as_deref())))
}

/// Request body of `PUT /projects/{id}/observability`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettingsRequest {
    /// Master switch: nothing ingests while off.
    pub enabled: Option<bool>,
    /// Accept OTLP traces, metrics and logs.
    pub otel_enabled: Option<bool>,
    /// Accept web-analytics collection.
    pub analytics_enabled: Option<bool>,
    /// Accept Sentry-compatible error ingest.
    pub error_tracking_enabled: Option<bool>,
    /// Accept session replay segments.
    pub replay_enabled: Option<bool>,
    /// Accept payment-provider revenue webhooks.
    pub revenue_enabled: Option<bool>,
    /// Keep pushed logs searchable centrally.
    pub log_search_enabled: Option<bool>,
    /// Rotate the ingest key; the new key is returned this once.
    pub rotate_key: Option<bool>,
    /// The revenue webhook secret (stored encrypted, never returned).
    pub revenue_secret: Option<String>,
    /// Which payment provider revenue webhooks are verified as.
    pub revenue_provider: Option<String>,
    /// Bytes of ingest allowed per month; `0` refuses all ingest.
    pub monthly_budget_bytes: Option<i64>,
    /// Days general observability data is kept.
    pub retention_days: Option<i32>,
    /// Days session replays are kept (short by design).
    pub replay_retention_days: Option<i32>,
    /// Mask form input in stored replays (on by default).
    pub mask_replay: Option<bool>,
    /// Hash visitor addresses instead of storing them (on by default).
    pub hash_ips: Option<bool>,
    /// Flag and exclude generated bot traffic by default.
    pub filter_bots: Option<bool>,
}

/// `PUT /projects/{id}/observability`: turn signals on or off, set budget
/// and retention, rotate the ingest key, set the revenue secret.
#[instrument(skip_all)]
#[utoipa::path(put, path = "/projects/{id}/observability", operation_id = "observability_update_settings", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let (row, created_key) = get_or_create_settings(&state, &proj).await?;
    if let Some(days) = body.retention_days
        && !(1..=3650).contains(&days)
    {
        return Err(refused("retention_days", "must be between 1 and 3650".to_owned()));
    }
    if let Some(days) = body.replay_retention_days
        && !(1..=365).contains(&days)
    {
        return Err(refused("replay_retention_days", "must be between 1 and 365".to_owned()));
    }
    if let Some(budget) = body.monthly_budget_bytes
        && budget < 0
    {
        return Err(refused("monthly_budget_bytes", "must not be negative".to_owned()));
    }
    let fresh_key =
        if body.rotate_key.unwrap_or(false) { Some(obs::new_ingest_key()) } else { created_key };
    let revenue_sealed = match &body.revenue_secret {
        None => None,
        Some(secret) if secret.is_empty() => None,
        Some(secret) => {
            if state.encryption_key.is_none() {
                return Err(refused(
                    "revenue_secret",
                    "set OXPLOY_DATA_KEY before storing a webhook secret".to_owned(),
                ));
            }
            Some(
                crate::crypto::encrypt_value(state.encryption_key.as_deref(), secret).map_err(
                    |_| ApiError::Internal("could not seal the webhook secret".to_owned()),
                )?,
            )
        }
    };
    let mut active: obs_settings::ActiveModel = row.clone().into();
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    if let Some(v) = body.otel_enabled {
        active.otel_enabled = Set(v);
    }
    if let Some(v) = body.analytics_enabled {
        active.analytics_enabled = Set(v);
    }
    if let Some(v) = body.error_tracking_enabled {
        active.error_tracking_enabled = Set(v);
    }
    if let Some(v) = body.replay_enabled {
        active.replay_enabled = Set(v);
    }
    if let Some(v) = body.revenue_enabled {
        active.revenue_enabled = Set(v);
    }
    if let Some(v) = body.log_search_enabled {
        active.log_search_enabled = Set(v);
    }
    if let Some(v) = body.monthly_budget_bytes {
        active.monthly_budget_bytes = Set(v);
    }
    if let Some(v) = body.retention_days {
        active.retention_days = Set(v);
    }
    if let Some(v) = body.replay_retention_days {
        active.replay_retention_days = Set(v);
    }
    if let Some(v) = body.mask_replay {
        active.mask_replay = Set(v);
    }
    if let Some(v) = body.hash_ips {
        active.hash_ips = Set(v);
    }
    if let Some(v) = body.filter_bots {
        active.filter_bots = Set(v);
    }
    if let Some(v) = &body.revenue_provider {
        let provider = v.trim().to_ascii_lowercase();
        if !matches!(provider.as_str(), "stripe" | "paddle" | "generic") {
            return Err(refused(
                "revenue_provider",
                "must be stripe, paddle or generic".to_owned(),
            ));
        }
        active.revenue_provider = Set(provider);
    }
    if let Some(sealed) = revenue_sealed {
        active.revenue_secret_hash = Set(Some(sealed));
    }
    if let Some(key) = &fresh_key {
        active.ingest_key_hash = Set(obs::sha256_hex(key));
    }
    active.updated_at = Set(now());
    let saved = active.update(&state.db).await?;
    Ok(Json(settings_view(&saved, fresh_key.as_deref())))
}

/// Query of `GET /projects/{id}/observability/traces`.
#[derive(Debug, Deserialize)]
pub struct TracesQuery {
    /// One trace to read end to end.
    pub trace_id: Option<String>,
    /// How many spans (or traces) to answer at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/traces`: a trace by id (every span,
/// root first), else the latest traces grouped, GenAI spans flagged.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/traces", operation_id = "observability_traces", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn traces(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TracesQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    if let Some(trace_id) = &query.trace_id {
        let spans = otel_span::Entity::find()
            .filter(otel_span::Column::SettingsId.eq(settings.id.clone()))
            .filter(otel_span::Column::TraceId.eq(trace_id.clone()))
            .order_by_asc(otel_span::Column::StartUnixNano)
            .all(&state.db)
            .await?;
        return Ok(Json(json!({
            "trace_id": trace_id,
            "spans": spans.iter().map(span_view).collect::<Vec<_>>(),
        })));
    }
    let spans = otel_span::Entity::find()
        .filter(otel_span::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(otel_span::Column::IngestedAt)
        .limit(500)
        .all(&state.db)
        .await?;
    let mut grouped: BTreeMap<String, Vec<&otel_span::Model>> = BTreeMap::new();
    for span in &spans {
        grouped.entry(span.trace_id.clone()).or_default().push(span);
    }
    let mut traces: Vec<Value> = grouped
        .into_iter()
        .map(|(trace_id, members)| {
            let root = members.iter().min_by_key(|s| s.start_unix_nano);
            let end = members.iter().map(|s| s.end_unix_nano).max().unwrap_or(0);
            let genai = members.iter().find_map(|s| {
                if !s.is_genai {
                    return None;
                }
                obs::genai_info(&obs::attrs_from_value(&s.attributes))
            });
            json!({
                "trace_id": trace_id,
                "span_count": members.len(),
                "name": root.map_or_else(String::new, |s| s.name.clone()),
                "service_name": root.and_then(|s| s.service_name.clone()),
                "duration_ns": root.map_or(0, |s| end.saturating_sub(s.start_unix_nano)),
                "has_error": members.iter().any(|s| s.status_code == 2),
                "has_genai": members.iter().any(|s| s.is_genai),
                "genai_model": genai.as_ref().and_then(|g| g.model.clone()),
                "genai_input_tokens": genai.as_ref().and_then(|g| g.input_tokens),
                "genai_output_tokens": genai.as_ref().and_then(|g| g.output_tokens),
                "genai_total_tokens": genai.as_ref().and_then(|g| g.total_tokens),
                "genai_cost": genai.as_ref().and_then(|g| g.cost),
                "start_unix_nano": root.map_or(0, |s| s.start_unix_nano),
            })
        })
        .collect();
    traces.sort_by_key(|t| {
        std::cmp::Reverse(t.get("start_unix_nano").and_then(Value::as_i64).unwrap_or(0))
    });
    traces.truncate(limit);
    Ok(Json(json!({ "traces": traces })))
}

/// Query of `GET /projects/{id}/observability/metrics`.
#[derive(Debug, Deserialize)]
pub struct MetricsQuery {
    /// One metric name to explore; without it, names with latest points.
    pub metric: Option<String>,
    /// Points per metric at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/metrics`: the metrics explorer —
/// distinct series with their recent points.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/metrics", operation_id = "observability_metrics", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn metrics(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    let mut find = otel_metric::Entity::find()
        .filter(otel_metric::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(otel_metric::Column::TimestampUnixNano);
    if let Some(name) = &query.metric {
        find = find.filter(otel_metric::Column::Name.eq(name.clone()));
    }
    let rows = find.limit(2000).all(&state.db).await?;
    let mut by_name: BTreeMap<String, Vec<&otel_metric::Model>> = BTreeMap::new();
    for row in &rows {
        by_name.entry(row.name.clone()).or_default().push(row);
    }
    let series: Vec<Value> = by_name
        .into_iter()
        .map(|(name, members)| {
            let first = members.first();
            json!({
                "name": name,
                "unit": first.map_or_else(String::new, |m| m.unit.clone()),
                "kind": first.map_or_else(String::new, |m| m.kind.clone()),
                "points": members.iter().take(limit).map(|m| json!({
                    "timestamp_unix_nano": m.timestamp_unix_nano,
                    "value": m.value,
                    "count": m.count,
                    "service_name": m.service_name,
                    "attributes": m.attributes,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(json!({ "metrics": series })))
}

/// Query of `GET /projects/{id}/observability/logs`.
#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    /// Substring the body must contain (case-insensitive).
    pub q: Option<String>,
    /// Exact severity text (`ERROR`, `INFO`, ...).
    pub severity: Option<String>,
    /// Service name.
    pub service: Option<String>,
    /// Include the lines around a match (context).
    pub context: Option<bool>,
    /// How many entries at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/logs`: central log search over
/// everything pushed to this project (OTLP logs and agent log lines),
/// newest first, with neighbours around a match when asked.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/logs", operation_id = "observability_logs", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let needle = query.q.as_deref().unwrap_or_default().to_ascii_lowercase();
    let rows = otel_log::Entity::find()
        .filter(otel_log::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(otel_log::Column::IngestedAt)
        .limit(1000)
        .all(&state.db)
        .await?;
    let matches = |row: &otel_log::Model| {
        (needle.is_empty() || row.body.to_ascii_lowercase().contains(&needle))
            && query.severity.as_deref().is_none_or(|s| row.severity_text.eq_ignore_ascii_case(s))
            && query.service.as_deref().is_none_or(|s| row.service_name.as_deref() == Some(s))
    };
    let mut entries: Vec<Value> = Vec::new();
    if query.context.unwrap_or(false) && !needle.is_empty() {
        let hit_positions: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches(r))
            .map(|(i, _)| i)
            .take(limit)
            .collect();
        let mut wanted: Vec<usize> = Vec::new();
        for pos in &hit_positions {
            for off in [-2i64, -1, 0, 1, 2] {
                let idx = i64::try_from(*pos).unwrap_or(0) + off;
                if idx >= 0 && usize::try_from(idx).is_ok() {
                    // rows are newest-first: a +off moves to older lines.
                    let idx = usize::try_from(idx).unwrap_or(0);
                    if idx < rows.len() && !wanted.contains(&idx) {
                        wanted.push(idx);
                    }
                }
            }
        }
        wanted.sort_unstable();
        for idx in wanted {
            let mut view = log_view(&rows[idx]);
            view["is_match"] = json!(matches(&rows[idx]));
            entries.push(view);
        }
    } else {
        for row in rows.iter().filter(|r| matches(r)).take(limit) {
            entries.push(log_view(row));
        }
    }
    Ok(Json(json!({ "logs": entries })))
}

/// Request body of `POST /projects/{id}/observability/dashboards`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDashboardRequest {
    /// Dashboard name.
    pub name: String,
    /// Panel definitions as JSON (metrics, traces, logs queries).
    pub definition: Value,
}

/// `GET /projects/{id}/observability/dashboards`: saved dashboards.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/dashboards", operation_id = "observability_list_dashboards", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_dashboards(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = obs_dashboard::Entity::find()
        .filter(obs_dashboard::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(obs_dashboard::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "dashboards": rows.iter().map(|r| json!({
        "id": r.id, "name": r.name, "definition": r.definition,
        "created_at": ts(r.created_at), "updated_at": ts(r.updated_at),
    })).collect::<Vec<_>>() })))
}

/// `POST /projects/{id}/observability/dashboards`: save a dashboard.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/dashboards", operation_id = "observability_create_dashboard", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_dashboard(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateDashboardRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(refused("name", "must be 1 to 100 characters".to_owned()));
    }
    if !body.definition.is_object() {
        return Err(refused("definition", "must be an object".to_owned()));
    }
    let at = now();
    let row = obs_dashboard::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        name: Set(name),
        definition: Set(body.definition),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({
        "id": row.id, "name": row.name, "definition": row.definition,
        "created_at": ts(row.created_at), "updated_at": ts(row.updated_at),
    })))
}

/// `DELETE /projects/{id}/observability/dashboards/{did}`.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/observability/dashboards/{did}", operation_id = "observability_delete_dashboard", tag = "observability", params(("id" = String, Path), ("did" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_dashboard(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, did)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = obs_dashboard::Entity::find_by_id(did.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("dashboard not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("dashboard not found".to_owned()));
    }
    row.delete(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Query of `GET /projects/{id}/observability/errors`.
#[derive(Debug, Deserialize)]
pub struct ErrorsQuery {
    /// One group's events.
    pub group_id: Option<String>,
    /// Group status filter (`unresolved`, `resolved`, `ignored`).
    pub status: Option<String>,
}

/// `GET /projects/{id}/observability/errors`: error groups by count, or
/// one group's events when `group_id` is given.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/errors", operation_id = "observability_errors", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn errors(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ErrorsQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    if let Some(group_id) = &query.group_id {
        let events = error_event::Entity::find()
            .filter(error_event::Column::SettingsId.eq(settings.id.clone()))
            .filter(error_event::Column::GroupId.eq(group_id.clone()))
            .order_by_desc(error_event::Column::ReceivedAt)
            .limit(100)
            .all(&state.db)
            .await?;
        return Ok(Json(json!({ "events": events.iter().map(|e| json!({
            "id": e.id, "sentry_event_id": e.sentry_event_id, "level": e.level,
            "platform": e.platform, "title": e.title, "culprit": e.culprit,
            "exception_type": e.exception_type, "exception_value": e.exception_value,
            "message": e.message, "stacktrace": e.stacktrace, "tags": e.tags,
            "received_at": ts(e.received_at),
        })).collect::<Vec<_>>() })));
    }
    let mut find = error_group::Entity::find()
        .filter(error_group::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(error_group::Column::Count);
    if let Some(status) = &query.status {
        find = find.filter(error_group::Column::Status.eq(status.clone()));
    }
    let groups = find.limit(200).all(&state.db).await?;
    Ok(Json(json!({ "groups": groups.iter().map(|g| json!({
        "id": g.id, "title": g.title, "culprit": g.culprit, "level": g.level,
        "exception_type": g.exception_type, "count": g.count,
        "first_seen": ts(g.first_seen), "last_seen": ts(g.last_seen),
        "status": g.status, "sample_event_id": g.sample_event_id,
    })).collect::<Vec<_>>() })))
}

/// Request body of `PATCH /projects/{id}/observability/errors/{gid}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateGroupRequest {
    /// `unresolved`, `resolved` or `ignored`.
    pub status: String,
}

/// `PATCH /projects/{id}/observability/errors/{gid}`: group status.
#[instrument(skip_all)]
#[utoipa::path(patch, path = "/projects/{id}/observability/errors/{gid}", operation_id = "observability_update_error_group", tag = "observability", params(("id" = String, Path), ("gid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_error_group(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, gid)): Path<(String, String)>,
    Json(body): Json<UpdateGroupRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let settings = require_settings(&state, &proj).await?;
    if !matches!(body.status.as_str(), "unresolved" | "resolved" | "ignored") {
        return Err(refused("status", "must be unresolved, resolved or ignored".to_owned()));
    }
    let group = error_group::Entity::find_by_id(gid.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("error group not found".to_owned()))?;
    if group.settings_id != settings.id {
        return Err(ApiError::NotFound("error group not found".to_owned()));
    }
    let mut active: error_group::ActiveModel = group.into();
    active.status = Set(body.status.clone());
    active.updated_at = Set(now());
    let saved = active.update(&state.db).await?;
    Ok(Json(json!({ "id": saved.id, "status": saved.status })))
}

fn rule_view(r: &error_alert_rule::Model) -> Value {
    json!({
        "id": r.id, "name": r.name, "group_id": r.group_id,
        "threshold_count": r.threshold_count, "window_secs": r.window_secs,
        "throttle_secs": r.throttle_secs, "enabled": r.enabled,
        "last_fired_at": ts_opt(r.last_fired_at), "created_at": ts(r.created_at),
    })
}

/// `GET /projects/{id}/observability/error-alerts`: alert rules.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/error-alerts", operation_id = "observability_list_error_rules", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_error_rules(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = error_alert_rule::Entity::find()
        .filter(error_alert_rule::Column::SettingsId.eq(settings.id.clone()))
        .order_by_asc(error_alert_rule::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "rules": rows.iter().map(rule_view).collect::<Vec<_>>() })))
}

/// Request body of `POST /projects/{id}/observability/error-alerts`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRuleRequest {
    /// Rule name.
    pub name: String,
    /// Only this group; absent means every group.
    pub group_id: Option<String>,
    /// Events in the window that fire the rule.
    pub threshold_count: i64,
    /// Window in seconds.
    pub window_secs: i64,
    /// Seconds between firings.
    #[serde(default)]
    pub throttle_secs: i64,
    /// Whether the rule is on.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// `POST /projects/{id}/observability/error-alerts`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/error-alerts", operation_id = "observability_create_error_rule", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_error_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateRuleRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(refused("name", "must be 1 to 100 characters".to_owned()));
    }
    if body.threshold_count < 1 {
        return Err(refused("threshold_count", "must be at least 1".to_owned()));
    }
    if body.window_secs < 60 {
        return Err(refused("window_secs", "must be at least 60".to_owned()));
    }
    let row = error_alert_rule::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        name: Set(name),
        group_id: Set(body.group_id.clone()),
        threshold_count: Set(body.threshold_count),
        window_secs: Set(body.window_secs),
        throttle_secs: Set(body.throttle_secs.max(0)),
        enabled: Set(body.enabled),
        last_fired_at: Set(None),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(rule_view(&row)))
}

/// `DELETE /projects/{id}/observability/error-alerts/{rid}`.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/observability/error-alerts/{rid}", operation_id = "observability_delete_error_rule", tag = "observability", params(("id" = String, Path), ("rid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_error_rule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, rid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = error_alert_rule::Entity::find_by_id(rid.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("alert rule not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("alert rule not found".to_owned()));
    }
    row.delete(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Query of `GET /projects/{id}/observability/analytics`.
#[derive(Debug, Deserialize)]
pub struct AnalyticsQuery {
    /// `summary` (default), `funnel` or `performance`.
    pub report: Option<String>,
    /// Funnel steps, comma separated (event names or page paths).
    pub steps: Option<String>,
    /// Window in days.
    pub days: Option<i64>,
}

fn top_counts<'a>(items: impl Iterator<Item = &'a str>, limit: usize) -> Vec<Value> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in items {
        *counts.entry(item.to_owned()).or_default() += 1;
    }
    let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    pairs
        .into_iter()
        .take(limit)
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect()
}

/// `GET /projects/{id}/observability/analytics`: summary (visitors,
/// pages, sources, events; bots excluded when filtering is on), a funnel
/// over ordered steps, or Core Web Vitals (performance).
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/analytics", operation_id = "observability_analytics_report", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn analytics_report(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let days = query.days.unwrap_or(30).clamp(1, 365);
    let since = now() - Duration::days(days);
    let rows = analytics_event::Entity::find()
        .filter(analytics_event::Column::SettingsId.eq(settings.id.clone()))
        .filter(analytics_event::Column::CreatedAt.gte(since))
        .order_by_asc(analytics_event::Column::CreatedAt)
        .limit(20000)
        .all(&state.db)
        .await?;
    let kept: Vec<&analytics_event::Model> =
        rows.iter().filter(|r| !(settings.filter_bots && r.is_bot)).collect();
    let report = query.report.as_deref().unwrap_or("summary");
    if report == "performance" {
        let mut series: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for row in kept.iter().filter(|r| r.kind == "performance") {
            if let Some(obj) = row.metrics.as_object() {
                for (key, value) in obj {
                    if let Some(n) = value.as_f64() {
                        series.entry(key.clone()).or_default().push(n);
                    }
                }
            }
        }
        let vitals: Vec<Value> = series
            .into_iter()
            .map(|(name, mut values)| {
                values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let avg = values.iter().sum::<f64>() / f64_of(values.len().max(1));
                let p75 = values.get((values.len() * 3) / 4).copied().unwrap_or(0.0);
                json!({ "name": name, "count": values.len(), "average": avg, "p75": p75 })
            })
            .collect();
        return Ok(Json(json!({ "report": "performance", "days": days, "vitals": vitals })));
    }
    if report == "funnel" {
        let steps: Vec<String> = query
            .steps
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if steps.len() < 2 {
            return Err(refused(
                "steps",
                "a funnel needs at least two comma-separated steps".to_owned(),
            ));
        }
        // One sequence per visitor, in time order; a step matches an
        // event name or a page path.
        let mut sequences_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in &kept {
            let label =
                row.event_name.clone().or_else(|| row.page_path.clone()).unwrap_or_default();
            if !label.is_empty() {
                sequences_map.entry(row.visitor_hash.clone()).or_default().push(label);
            }
        }
        let sequences: Vec<Vec<String>> = sequences_map.into_values().collect();
        let counts = obs::funnel_counts(&sequences, &steps);
        let funnel_steps: Vec<Value> = steps
            .iter()
            .enumerate()
            .map(|(i, step)| {
                let count = counts.get(i).copied().unwrap_or(0);
                let pct = if counts.first().copied().unwrap_or(0) == 0 {
                    0.0
                } else {
                    f64_of(count) / f64_of(counts[0]) * 100.0
                };
                json!({ "step": step, "visitors": count, "percent_of_first": pct })
            })
            .collect();
        return Ok(Json(json!({ "report": "funnel", "days": days, "steps": funnel_steps })));
    }
    let visitors: std::collections::BTreeSet<&str> =
        kept.iter().map(|r| r.visitor_hash.as_str()).collect();
    let sessions: std::collections::BTreeSet<&str> =
        kept.iter().filter_map(|r| r.session_hash.as_deref()).collect();
    let pageviews = kept.iter().filter(|r| r.kind == "pageview").count();
    let bots = rows.iter().filter(|r| r.is_bot).count();
    Ok(Json(json!({
        "report": "summary",
        "days": days,
        "totals": {
            "pageviews": pageviews,
            "visitors": visitors.len(),
            "sessions": sessions.len(),
            "events": kept.iter().filter(|r| r.kind == "custom").count(),
            "bot_events_filtered": if settings.filter_bots { bots } else { 0 },
            "bot_events": bots,
        },
        "pages": top_counts(kept.iter().filter_map(|r| r.page_path.as_deref()), 20),
        "sources": top_counts(kept.iter().map(|r| r.source.as_str()), 20),
        "events": top_counts(kept.iter().filter_map(|r| r.event_name.as_deref()), 20),
        "browsers": top_counts(kept.iter().map(|r| r.browser.as_str()), 10),
        "devices": top_counts(kept.iter().map(|r| r.device.as_str()), 10),
    })))
}

/// Query of `GET /projects/{id}/observability/replays`.
#[derive(Debug, Deserialize)]
pub struct ReplaysQuery {
    /// One session's segments (the stored, masked events).
    pub id: Option<String>,
    /// Sessions at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/replays`: recorded sessions (masked
/// at ingest), or one session's events for playback.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/replays", operation_id = "observability_replays", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn replays(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ReplaysQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    if let Some(session_id) = &query.id {
        let rows = session_replay::Entity::find()
            .filter(session_replay::Column::SettingsId.eq(settings.id.clone()))
            .filter(session_replay::Column::SessionKey.eq(session_id.clone()))
            .order_by_asc(session_replay::Column::CreatedAt)
            .all(&state.db)
            .await?;
        let mut events: Vec<Value> = Vec::new();
        for row in &rows {
            if let Some(arr) = row.events.as_array() {
                events.extend(arr.iter().cloned());
            }
        }
        return Ok(Json(json!({ "session_id": session_id, "events": events })));
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let rows = session_replay::Entity::find()
        .filter(session_replay::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(session_replay::Column::CreatedAt)
        .limit(500)
        .all(&state.db)
        .await?;
    let mut grouped: BTreeMap<String, Vec<&session_replay::Model>> = BTreeMap::new();
    for row in &rows {
        grouped.entry(row.session_key.clone()).or_default().push(row);
    }
    let sessions: Vec<Value> = grouped
        .into_iter()
        .map(|(session_key, members)| {
            let first = members.last();
            json!({
                "session_id": session_key,
                "segments": members.len(),
                "event_count": members.iter().map(|m| m.event_count).sum::<i32>(),
                "size_bytes": members.iter().map(|m| m.size_bytes).sum::<i64>(),
                "started_at": ts_opt(first.and_then(|m| m.started_at)),
                "last_segment_at": first.map_or(Value::Null, |m| Value::String(ts(m.created_at))),
            })
        })
        .collect();
    let mut sessions = sessions;
    sessions.truncate(limit);
    Ok(Json(json!({ "sessions": sessions })))
}

fn monitor_view(m: &uptime_monitor::Model) -> Value {
    json!({
        "id": m.id, "name": m.name, "url": m.url, "method": m.method,
        "expected_status": m.expected_status, "interval_secs": m.interval_secs,
        "timeout_secs": m.timeout_secs, "enabled": m.enabled,
        "last_status": m.last_status, "last_status_code": m.last_status_code,
        "last_latency_ms": m.last_latency_ms,
        "consecutive_failures": m.consecutive_failures,
        "last_checked_at": ts_opt(m.last_checked_at),
        "created_at": ts(m.created_at), "updated_at": ts(m.updated_at),
    })
}

/// `GET /projects/{id}/observability/monitors`.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/monitors", operation_id = "observability_list_monitors", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_monitors(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = uptime_monitor::Entity::find()
        .filter(uptime_monitor::Column::SettingsId.eq(settings.id.clone()))
        .order_by_asc(uptime_monitor::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "monitors": rows.iter().map(monitor_view).collect::<Vec<_>>() })))
}

/// Request body for creating a monitor.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMonitorRequest {
    /// Monitor name.
    pub name: String,
    /// URL to check.
    pub url: String,
    /// `GET` or `HEAD`.
    #[serde(default)]
    pub method: Option<String>,
    /// Status that counts as up; `0` means any below 400.
    #[serde(default)]
    pub expected_status: i32,
    /// Seconds between checks (minimum 10).
    #[serde(default = "sixty")]
    pub interval_secs: i32,
    /// Seconds a check may take.
    #[serde(default = "ten")]
    pub timeout_secs: i32,
}

fn sixty() -> i32 {
    60
}
fn ten() -> i32 {
    10
}

/// `POST /projects/{id}/observability/monitors`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/monitors", operation_id = "observability_create_monitor", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateMonitorRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(refused("name", "must be 1 to 100 characters".to_owned()));
    }
    if let Err(why) = obs::validate_outbound_url(&body.url) {
        return Err(refused("url", why));
    }
    let method = body.method.clone().unwrap_or_else(|| "GET".to_owned()).to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "HEAD") {
        return Err(refused("method", "must be GET or HEAD".to_owned()));
    }
    let at = now();
    let row = uptime_monitor::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        name: Set(name),
        url: Set(body.url.trim().to_owned()),
        method: Set(method),
        expected_status: Set(body.expected_status),
        interval_secs: Set(body.interval_secs.max(10)),
        timeout_secs: Set(body.timeout_secs.clamp(1, 120)),
        enabled: Set(true),
        last_status: Set(None),
        last_checked_at: Set(None),
        last_status_code: Set(None),
        last_latency_ms: Set(None),
        consecutive_failures: Set(0),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(monitor_view(&row)))
}

/// Request body of `PATCH /projects/{id}/observability/monitors/{mid}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateMonitorRequest {
    /// New name.
    pub name: Option<String>,
    /// New URL.
    pub url: Option<String>,
    /// Whether checks run.
    pub enabled: Option<bool>,
    /// Seconds between checks.
    pub interval_secs: Option<i32>,
}

async fn monitor_of(
    state: &AppState,
    settings: &obs_settings::Model,
    mid: &str,
) -> Result<uptime_monitor::Model, ApiError> {
    let row = uptime_monitor::Entity::find_by_id(mid.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("monitor not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("monitor not found".to_owned()));
    }
    Ok(row)
}

/// `PATCH /projects/{id}/observability/monitors/{mid}`.
#[instrument(skip_all)]
#[utoipa::path(patch, path = "/projects/{id}/observability/monitors/{mid}", operation_id = "observability_update_monitor", tag = "observability", params(("id" = String, Path), ("mid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
    Json(body): Json<UpdateMonitorRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = monitor_of(&state, &settings, &mid).await?;
    if let Some(url) = &body.url
        && let Err(why) = obs::validate_outbound_url(url)
    {
        return Err(refused("url", why));
    }
    let mut active: uptime_monitor::ActiveModel = row.into();
    if let Some(v) = body.name {
        active.name = Set(v);
    }
    if let Some(v) = body.url {
        active.url = Set(v);
    }
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    if let Some(v) = body.interval_secs {
        active.interval_secs = Set(v.max(10));
    }
    active.updated_at = Set(now());
    let saved = active.update(&state.db).await?;
    Ok(Json(monitor_view(&saved)))
}

/// `DELETE /projects/{id}/observability/monitors/{mid}`.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/observability/monitors/{mid}", operation_id = "observability_delete_monitor", tag = "observability", params(("id" = String, Path), ("mid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = monitor_of(&state, &settings, &mid).await?;
    row.delete(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// `POST /projects/{id}/observability/monitors/{mid}/check`: run one
/// check now (the same code the tick runs).
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/monitors/{mid}/check", operation_id = "observability_check_monitor", tag = "observability", params(("id" = String, Path), ("mid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn check_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, mid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Execute).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = monitor_of(&state, &settings, &mid).await?;
    let check = oxploy_jobs::observability::check_monitor(&state.db, &settings, &row)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({
        "ok": check.ok, "status_code": check.status_code,
        "latency_ms": check.latency_ms, "error": check.error,
        "checked_at": ts(check.checked_at),
    })))
}

fn cron_view(c: &cron_monitor::Model) -> Value {
    json!({
        "id": c.id, "name": c.name, "slug": c.slug,
        "expected_interval_secs": c.expected_interval_secs,
        "grace_secs": c.grace_secs, "enabled": c.enabled,
        "last_checkin_at": ts_opt(c.last_checkin_at),
        "last_status": c.last_status,
        "checkin_path": format!("/api/v1/ingest/{}/cron/{}", c.settings_id, c.slug),
        "created_at": ts(c.created_at), "updated_at": ts(c.updated_at),
    })
}

/// `GET /projects/{id}/observability/cron-monitors`.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/cron-monitors", operation_id = "observability_list_cron_monitors", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_cron_monitors(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = cron_monitor::Entity::find()
        .filter(cron_monitor::Column::SettingsId.eq(settings.id.clone()))
        .order_by_asc(cron_monitor::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "cron_monitors": rows.iter().map(cron_view).collect::<Vec<_>>() })))
}

/// Request body of `POST /projects/{id}/observability/cron-monitors`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateCronMonitorRequest {
    /// Monitor name.
    pub name: String,
    /// Check-in slug (in the path a job pings).
    pub slug: String,
    /// Seconds between expected check-ins.
    pub expected_interval_secs: i64,
    /// Seconds of grace after the interval.
    #[serde(default)]
    pub grace_secs: i64,
}

/// `POST /projects/{id}/observability/cron-monitors`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/cron-monitors", operation_id = "observability_create_cron_monitor", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_cron_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateCronMonitorRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    if !obs::is_valid_slug(&body.slug) {
        return Err(refused("slug", "must be 1 to 64 letters, digits, '-' or '_'".to_owned()));
    }
    if body.expected_interval_secs < 1 {
        return Err(refused("expected_interval_secs", "must be at least 1".to_owned()));
    }
    let at = now();
    let row = cron_monitor::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        name: Set(body.name.trim().to_owned()),
        slug: Set(body.slug.trim().to_owned()),
        expected_interval_secs: Set(body.expected_interval_secs),
        grace_secs: Set(body.grace_secs.max(0)),
        enabled: Set(true),
        last_checkin_at: Set(None),
        last_status: Set("never".to_owned()),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(cron_view(&row)))
}

/// `DELETE /projects/{id}/observability/cron-monitors/{cid}`.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/observability/cron-monitors/{cid}", operation_id = "observability_delete_cron_monitor", tag = "observability", params(("id" = String, Path), ("cid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_cron_monitor(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, cid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = cron_monitor::Entity::find_by_id(cid.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("cron monitor not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("cron monitor not found".to_owned()));
    }
    row.delete(&state.db).await?;
    Ok(Json(json!({ "deleted": true })))
}

fn alarm_view(a: &alarm::Model) -> Value {
    json!({
        "id": a.id, "kind": a.kind, "source_id": a.source_id, "name": a.name,
        "severity": a.severity, "status": a.status, "message": a.message,
        "fired_at": ts(a.fired_at), "resolved_at": ts_opt(a.resolved_at),
        "silenced_until": ts_opt(a.silenced_until),
        "last_notified_at": ts_opt(a.last_notified_at),
        "created_at": ts(a.created_at), "updated_at": ts(a.updated_at),
    })
}

/// `GET /projects/{id}/observability/alarms`.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/alarms", operation_id = "observability_list_alarms", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_alarms(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = alarm::Entity::find()
        .filter(alarm::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(alarm::Column::FiredAt)
        .limit(200)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "alarms": rows.iter().map(alarm_view).collect::<Vec<_>>() })))
}

/// Request body of `POST /projects/{id}/observability/alarms/{aid}/silence`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SilenceRequest {
    /// Seconds to silence for; default one hour.
    #[serde(default)]
    pub silence_secs: Option<i64>,
}

/// `POST /projects/{id}/observability/alarms/{aid}/silence`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/alarms/{aid}/silence", operation_id = "observability_silence_alarm", tag = "observability", params(("id" = String, Path), ("aid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn silence_alarm(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, aid)): Path<(String, String)>,
    Json(body): Json<SilenceRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = alarm::Entity::find_by_id(aid.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("alarm not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("alarm not found".to_owned()));
    }
    let secs = body.silence_secs.unwrap_or(3600).clamp(1, 365 * 86_400);
    let mut active: alarm::ActiveModel = row.into();
    active.status = Set("silenced".to_owned());
    active.silenced_until = Set(Some(now() + Duration::seconds(secs)));
    active.updated_at = Set(now());
    let saved = active.update(&state.db).await?;
    Ok(Json(alarm_view(&saved)))
}

fn page_view(p: &status_page::Model) -> Value {
    json!({
        "id": p.id, "slug": p.slug, "title": p.title, "description": p.description,
        "domain": p.domain, "published": p.published, "monitor_ids": p.monitor_ids,
        "created_at": ts(p.created_at), "updated_at": ts(p.updated_at),
    })
}

/// `GET /projects/{id}/observability/status-pages`.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/status-pages", operation_id = "observability_list_status_pages", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_status_pages(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = status_page::Entity::find()
        .filter(status_page::Column::SettingsId.eq(settings.id.clone()))
        .order_by_asc(status_page::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!({ "status_pages": rows.iter().map(page_view).collect::<Vec<_>>() })))
}

/// Request body of `POST /projects/{id}/observability/status-pages`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePageRequest {
    /// Page slug (public path).
    pub slug: String,
    /// Page title.
    pub title: String,
    /// Optional description.
    pub description: Option<String>,
    /// Optional custom domain it is served under (recorded).
    pub domain: Option<String>,
    /// Monitor ids shown on the page.
    #[serde(default)]
    pub monitor_ids: Vec<String>,
    /// Whether the page is public.
    #[serde(default)]
    pub published: bool,
}

/// `POST /projects/{id}/observability/status-pages`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/status-pages", operation_id = "observability_create_status_page", tag = "observability", params(("id" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_status_page(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreatePageRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    if !obs::is_valid_slug(&body.slug) {
        return Err(refused("slug", "must be 1 to 64 letters, digits, '-' or '_'".to_owned()));
    }
    let at = now();
    let domain = body
        .domain
        .as_deref()
        .map(oxploy_domain::managed_dns::normalize_host)
        .filter(|s| !s.is_empty());
    let row = status_page::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        slug: Set(body.slug.trim().to_owned()),
        title: Set(body.title.trim().to_owned()),
        description: Set(body.description.clone()),
        domain: Set(domain),
        published: Set(body.published),
        monitor_ids: Set(json!(body.monitor_ids)),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    if row.published
        && row.domain.is_some()
        && let Err(e) = super::panel_domain::sync_panel_routes(&state).await
    {
        tracing::warn!(error = ?e, "failed to sync proxy routes for a status page domain");
    }
    Ok(Json(page_view(&row)))
}

async fn page_of(
    state: &AppState,
    settings: &obs_settings::Model,
    pid: &str,
) -> Result<status_page::Model, ApiError> {
    let row = status_page::Entity::find_by_id(pid.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("status page not found".to_owned()))?;
    if row.settings_id != settings.id {
        return Err(ApiError::NotFound("status page not found".to_owned()));
    }
    Ok(row)
}

/// `GET /projects/{id}/observability/status-pages/{pid}`: the page with
/// its monitors' current state and its incidents.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/status-pages/{pid}", operation_id = "observability_get_status_page", tag = "observability", params(("id" = String, Path), ("pid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn get_status_page(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let page = page_of(&state, &settings, &pid).await?;
    Ok(Json(public_status_value(&state, &page).await?))
}

/// The public face of a page: published monitors with their status and
/// 24h uptime, and the incidents. Shared by the authed preview and the
/// public route, which refuses unpublished pages before calling this.
pub(crate) async fn public_status_value(
    state: &AppState,
    page: &status_page::Model,
) -> Result<Value, ApiError> {
    let monitor_ids: Vec<String> = page.monitor_ids.as_array().map_or_else(Vec::new, |arr| {
        arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    });
    let monitors = if monitor_ids.is_empty() {
        Vec::new()
    } else {
        uptime_monitor::Entity::find()
            .filter(uptime_monitor::Column::Id.is_in(monitor_ids.clone()))
            .all(&state.db)
            .await?
    };
    let fractions = oxploy_jobs::observability::uptime_fractions(&state.db, &monitor_ids)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let monitor_views: Vec<Value> = monitors
        .iter()
        .map(|m| {
            json!({
                "id": m.id, "name": m.name, "status": m.last_status,
                "uptime_24h": fractions.get(&m.id),
                "last_checked_at": ts_opt(m.last_checked_at),
            })
        })
        .collect();
    let overall =
        if monitor_views.iter().any(|m| m.get("status").and_then(Value::as_str) == Some("down")) {
            "outage"
        } else if monitor_views.is_empty() {
            "unknown"
        } else {
            "operational"
        };
    let incidents = status_incident::Entity::find()
        .filter(status_incident::Column::PageId.eq(page.id.clone()))
        .order_by_desc(status_incident::Column::CreatedAt)
        .limit(20)
        .all(&state.db)
        .await?;
    Ok(json!({
        "id": page.id, "slug": page.slug, "title": page.title,
        "description": page.description, "domain": page.domain,
        "published": page.published, "overall_status": overall,
        "monitors": monitor_views,
        "incidents": incidents.iter().map(|i| json!({
            "id": i.id, "title": i.title, "body": i.body, "status": i.status,
            "updates": i.updates, "created_at": ts(i.created_at),
            "updated_at": ts(i.updated_at), "resolved_at": ts_opt(i.resolved_at),
        })).collect::<Vec<_>>(),
    }))
}

/// Request body of `PATCH /projects/{id}/observability/status-pages/{pid}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePageRequest {
    /// New title.
    pub title: Option<String>,
    /// New description.
    pub description: Option<String>,
    /// Custom domain recorded for the page.
    pub domain: Option<String>,
    /// Whether the page is public.
    pub published: Option<bool>,
    /// Monitor ids shown.
    pub monitor_ids: Option<Vec<String>>,
}

/// `PATCH /projects/{id}/observability/status-pages/{pid}`.
#[instrument(skip_all)]
#[utoipa::path(patch, path = "/projects/{id}/observability/status-pages/{pid}", operation_id = "observability_update_status_page", tag = "observability", params(("id" = String, Path), ("pid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_status_page(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
    Json(body): Json<UpdatePageRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = page_of(&state, &settings, &pid).await?;
    let mut active: status_page::ActiveModel = row.into();
    if let Some(v) = body.title {
        active.title = Set(v);
    }
    if let Some(v) = body.description {
        active.description = Set(Some(v));
    }
    let domain_changed = body.domain.is_some();
    if let Some(v) = body.domain {
        let v = oxploy_domain::managed_dns::normalize_host(&v);
        active.domain = Set(if v.is_empty() { None } else { Some(v) });
    }
    let published_changed = body.published.is_some();
    if let Some(v) = body.published {
        active.published = Set(v);
    }
    if let Some(v) = body.monitor_ids {
        active.monitor_ids = Set(json!(v));
    }
    active.updated_at = Set(now());
    let saved = active.update(&state.db).await?;
    if (domain_changed || published_changed)
        && let Err(e) = super::panel_domain::sync_panel_routes(&state).await
    {
        tracing::warn!(error = ?e, "failed to sync proxy routes for a status page domain");
    }
    Ok(Json(page_view(&saved)))
}

/// `DELETE /projects/{id}/observability/status-pages/{pid}`.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/observability/status-pages/{pid}", operation_id = "observability_delete_status_page", tag = "observability", params(("id" = String, Path), ("pid" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_status_page(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let settings = require_settings(&state, &proj).await?;
    let row = page_of(&state, &settings, &pid).await?;
    let had_domain = row.published && row.domain.is_some();
    row.delete(&state.db).await?;
    if had_domain && let Err(e) = super::panel_domain::sync_panel_routes(&state).await {
        tracing::warn!(error = ?e, "failed to sync proxy routes for a status page domain");
    }
    Ok(Json(json!({ "deleted": true })))
}

/// Request body of `POST .../status-pages/{pid}/incidents`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateIncidentRequest {
    /// Incident title.
    pub title: String,
    /// What is happening.
    #[serde(default)]
    pub body: String,
}

/// `POST /projects/{id}/observability/status-pages/{pid}/incidents`.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/observability/status-pages/{pid}/incidents", operation_id = "observability_create_incident", tag = "observability", params(("id" = String, Path), ("pid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_incident(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, pid)): Path<(String, String)>,
    Json(body): Json<CreateIncidentRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Create).await?;
    let settings = require_settings(&state, &proj).await?;
    let page = page_of(&state, &settings, &pid).await?;
    let at = now();
    let row = status_incident::ActiveModel {
        id: Set(new_id()),
        page_id: Set(page.id.clone()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        title: Set(body.title.trim().to_owned()),
        body: Set(body.body.clone()),
        status: Set("investigating".to_owned()),
        updates: Set(json!([{ "body": body.body, "status": "investigating", "at": ts(at) }])),
        created_at: Set(at),
        updated_at: Set(at),
        resolved_at: Set(None),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({
        "id": row.id, "title": row.title, "body": row.body, "status": row.status,
        "created_at": ts(row.created_at),
    })))
}

/// Request body of `PATCH .../status-pages/{pid}/incidents/{iid}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateIncidentRequest {
    /// `investigating`, `identified`, `monitoring` or `resolved`.
    pub status: Option<String>,
    /// An update note appended to the incident.
    pub body: Option<String>,
}

/// `PATCH /projects/{id}/observability/status-pages/{pid}/incidents/{iid}`.
#[instrument(skip_all)]
#[utoipa::path(patch, path = "/projects/{id}/observability/status-pages/{pid}/incidents/{iid}", operation_id = "observability_update_incident", tag = "observability", params(("id" = String, Path), ("pid" = String, Path), ("iid" = String, Path)), request_body = Object, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_incident(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, pid, iid)): Path<(String, String, String)>,
    Json(body): Json<UpdateIncidentRequest>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let settings = require_settings(&state, &proj).await?;
    let page = page_of(&state, &settings, &pid).await?;
    let row = status_incident::Entity::find_by_id(iid.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("incident not found".to_owned()))?;
    if row.page_id != page.id {
        return Err(ApiError::NotFound("incident not found".to_owned()));
    }
    let status = body.status.clone().unwrap_or_else(|| row.status.clone());
    if !matches!(status.as_str(), "investigating" | "identified" | "monitoring" | "resolved") {
        return Err(refused(
            "status",
            "must be investigating, identified, monitoring or resolved".to_owned(),
        ));
    }
    let at = now();
    let mut updates = row.updates.as_array().cloned().unwrap_or_default();
    updates.push(json!({
        "body": body.body.clone().unwrap_or_default(),
        "status": status.clone(),
        "at": ts(at),
    }));
    let mut active: status_incident::ActiveModel = row.into();
    active.status = Set(status.clone());
    active.updates = Set(Value::Array(updates));
    if let Some(text) = &body.body
        && !text.is_empty()
    {
        active.body = Set(text.clone());
    }
    if status == "resolved" {
        active.resolved_at = Set(Some(at));
    }
    active.updated_at = Set(at);
    let saved = active.update(&state.db).await?;
    Ok(Json(json!({
        "id": saved.id, "status": saved.status, "updates": saved.updates,
        "resolved_at": ts_opt(saved.resolved_at),
    })))
}

/// Query of `GET /projects/{id}/observability/revenue`.
#[derive(Debug, Deserialize)]
pub struct RevenueQuery {
    /// Events at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/revenue`: totals per currency and
/// the counted events (amounts in cents, as the providers send them).
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/revenue", operation_id = "observability_revenue_report", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn revenue_report(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RevenueQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = revenue_event::Entity::find()
        .filter(revenue_event::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(revenue_event::Column::OccurredAt)
        .limit(5000)
        .all(&state.db)
        .await?;
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();
    for row in &rows {
        *totals.entry(row.currency.clone()).or_default() += row.amount_cents;
    }
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    Ok(Json(json!({
        "totals_by_currency": totals,
        "count": rows.len(),
        "events": rows.iter().take(limit).map(|r| json!({
            "id": r.id, "provider": r.provider, "provider_event_id": r.provider_event_id,
            "kind": r.kind, "amount_cents": r.amount_cents, "currency": r.currency,
            "occurred_at": ts(r.occurred_at), "received_at": ts(r.received_at),
        })).collect::<Vec<_>>(),
    })))
}

/// Query of `GET /projects/{id}/observability/requests`.
#[derive(Debug, Deserialize)]
pub struct RequestsQuery {
    /// Entries at most.
    pub limit: Option<usize>,
}

/// `GET /projects/{id}/observability/requests`: per-route request stats.
///
/// From pushed proxy lines, plus the recent lines themselves, merged with
/// the panel's Traefik/Caddy collector rollups (OBS-019) for the same routes.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/observability/requests", operation_id = "observability_request_report", tag = "observability", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn request_report(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let settings = require_settings(&state, &proj).await?;
    let rows = obs_request_log::Entity::find()
        .filter(obs_request_log::Column::SettingsId.eq(settings.id.clone()))
        .order_by_desc(obs_request_log::Column::CreatedAt)
        .limit(5000)
        .all(&state.db)
        .await?;
    // (count, errors, latency_sum_ms, source)
    let mut by_route: BTreeMap<(String, String), (usize, usize, i64)> = BTreeMap::new();
    for row in &rows {
        let entry = by_route.entry((row.method.clone(), row.route.clone())).or_default();
        entry.0 += 1;
        if row.status_code >= 400 {
            entry.1 += 1;
        }
        entry.2 += i64::from(row.latency_ms);
    }

    // Merge the panel's own Traefik/Caddy collector rollups (OBS-019).
    // These are per-server path aggregates; fold path-dimension totals into
    // the report so the panel's built-in collector is not a separate silo.
    let rollups = traffic_rollup::Entity::find()
        .filter(traffic_rollup::Column::Dimension.eq("path"))
        .filter(traffic_rollup::Column::Grain.eq("hourly"))
        .all(&state.db)
        .await
        .unwrap_or_default();
    let mut collector_by_route: BTreeMap<String, (usize, usize, i64)> = BTreeMap::new();
    for row in &rollups {
        let route = row.value.clone();
        let entry = collector_by_route.entry(route.clone()).or_default();
        let count = usize::try_from(row.requests).unwrap_or(0);
        entry.0 += count;
        entry.1 += usize::try_from(row.s4xx + row.s5xx).unwrap_or(0);
        entry.2 += row.duration_ms_sum;
        // Merge into the main stats as method-less (collector) route totals.
        let key = ("*".to_owned(), route);
        let main = by_route.entry(key).or_insert((0, 0, 0));
        // Only add collector numbers when there is no pushed line for this route
        // to avoid double-counting; collector is surfaced separately regardless.
        if main.0 == 0 {
            main.0 += count;
            main.1 += usize::try_from(row.s4xx + row.s5xx).unwrap_or(0);
            main.2 += row.duration_ms_sum;
        }
    }

    let mut stats: Vec<Value> = by_route
        .into_iter()
        .map(|((method, route), (count, errors, latency_sum))| {
            json!({
                "method": method, "route": route, "count": count, "errors": errors,
                "avg_latency_ms": if count == 0 { 0 } else { latency_sum / i64::try_from(count).unwrap_or(1) },
            })
        })
        .collect();
    stats.sort_by_key(|s| std::cmp::Reverse(s.get("count").and_then(Value::as_u64).unwrap_or(0)));

    let mut collector_stats: Vec<Value> = collector_by_route
        .into_iter()
        .map(|(route, (count, errors, latency_sum))| {
            json!({
                "route": route, "count": count, "errors": errors,
                "avg_latency_ms": if count == 0 { 0 } else { latency_sum / i64::try_from(count).unwrap_or(1) },
                "source": "traefik_collector",
            })
        })
        .collect();
    collector_stats
        .sort_by_key(|s| std::cmp::Reverse(s.get("count").and_then(Value::as_u64).unwrap_or(0)));

    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    Ok(Json(json!({
        "stats_by_route": stats,
        "collector_stats_by_route": collector_stats,
        "entries": rows.iter().take(limit).map(|r| json!({
            "id": r.id, "method": r.method, "route": r.route, "path": r.path,
            "status_code": r.status_code, "latency_ms": r.latency_ms,
            "service_name": r.service_name, "server_id": r.server_id,
            "request_at": ts_opt(r.request_at), "created_at": ts(r.created_at),
        })).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_view_never_carries_a_hash() {
        let at = OffsetDateTime::UNIX_EPOCH;
        let row = obs_settings::Model {
            id: "s1".into(),
            project_id: "p1".into(),
            organization_id: "o1".into(),
            enabled: true,
            otel_enabled: true,
            analytics_enabled: false,
            error_tracking_enabled: false,
            replay_enabled: false,
            revenue_enabled: false,
            log_search_enabled: false,
            ingest_key_hash: "deadbeef".into(),
            revenue_secret_hash: None,
            revenue_provider: "stripe".into(),
            monthly_budget_bytes: 10,
            ingest_bytes_month: 0,
            dropped_events: 0,
            retention_days: 30,
            replay_retention_days: 7,
            mask_replay: true,
            hash_ips: true,
            filter_bots: true,
            created_at: at,
            updated_at: at,
        };
        let view = settings_view(&row, None);
        assert!(view.get("ingest_key_hash").is_none());
        assert_eq!(view["ingest_key"], Value::Null);
        assert_eq!(settings_view(&row, Some("oxp_secret"))["ingest_key"], json!("oxp_secret"));
    }
}
