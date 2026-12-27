//! Per-server health checks, disk thresholds, and Docker cleanup execution
//! history (SRV-013, SRV-014, SRV-018; P11.S05).
//!
//! All endpoints accept either a remote server's id or `"local"` for the panel
//! host:
//! - `GET /servers/{id}/health`: current reachability, Docker usability, disk
//!   usage reading, alert flags, and check/cleanup thresholds.
//! - `PUT /servers/{id}/health`: update check intervals, thresholds, mount
//!   path, and cleanup policy options.
//! - `POST /servers/{id}/health/check`: run an immediate reachability and disk
//!   check (applying the same alert and threshold-cleanup state machine).
//! - `GET /servers/{id}/cleanup-executions`: list recorded Docker cleanup runs,
//!   newest first.
//! - `POST /servers/{id}/cleanup`: enqueue an on-demand Docker cleanup job
//!   (`202 Accepted` with `job_id`).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{docker_cleanup_execution, server_health};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::is_local_server_id;
use oxploy_jobs::cleanup;
use oxploy_jobs::server_health as health_jobs;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::instrument;

use super::{actor_of, field_validation_error};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Default number of cleanup execution history rows returned.
const DEFAULT_EXECUTIONS_LIMIT: u64 = 50;

fn fmt_ts(ts: OffsetDateTime) -> String {
    ts.format(&Rfc3339).unwrap_or_default()
}

/// Resolve `{id}` to `(canonical_id, Option<remote_id>)`, returning 404 when
/// a non-local server does not exist.
async fn resolve_target(state: &AppState, id: &str) -> Result<(String, Option<String>), ApiError> {
    if is_local_server_id(Some(id)) {
        return Ok(("local".to_owned(), None));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    Ok((id.to_owned(), Some(id.to_owned())))
}

/// Health status and configuration of a server (`GET` / `PUT /servers/{id}/health`).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerHealthResponse {
    /// Server id, or `"local"` for the panel host.
    pub server_id: String,
    /// Whether the server is currently reachable.
    pub is_reachable: bool,
    /// Whether Docker responds on the server.
    pub is_usable: bool,
    /// Consecutive failed reachability probes.
    pub unreachable_count: i32,
    /// Consecutive failed probes required before marking unreachable and alerting.
    pub unreachable_threshold: i32,
    /// When the current unreachable outage started, RFC 3339.
    pub unreachable_since: Option<String>,
    /// Whether an unreachable alert has been emitted for the current outage.
    pub unreachable_alert_sent: bool,
    /// Last reachability or Docker probe error.
    pub last_reachability_error: Option<String>,
    /// When reachability was last checked, RFC 3339.
    pub last_reachability_checked_at: Option<String>,
    /// Seconds between periodic reachability checks.
    pub reachability_check_interval_secs: i32,
    /// Last observed disk usage percentage (0..=100).
    pub disk_usage_percent: Option<i32>,
    /// Mount point checked by `df -P`.
    pub disk_mount: String,
    /// Disk usage percentage at or above which a high-disk alert fires.
    pub disk_alert_threshold: i32,
    /// Whether a high-disk alert is currently active.
    pub disk_alert_active: bool,
    /// When the last high-disk alert was sent, RFC 3339.
    pub last_disk_alert_at: Option<String>,
    /// When disk usage was last checked, RFC 3339.
    pub last_disk_checked_at: Option<String>,
    /// Seconds between periodic disk checks.
    pub disk_check_interval_secs: i32,
    /// Disk usage percentage at or above which Docker cleanup runs.
    pub docker_cleanup_threshold: i32,
    /// Whether crossing `docker_cleanup_threshold` automatically queues cleanup.
    pub auto_cleanup_on_threshold: bool,
    /// Whether scheduled nightly cleanup runs even below `docker_cleanup_threshold`.
    pub force_docker_cleanup: bool,
    /// Whether automatic/scheduled cleanup prunes unused Docker volumes.
    pub delete_unused_volumes: bool,
    /// Whether automatic/scheduled cleanup prunes unused Docker networks.
    pub delete_unused_networks: bool,
    /// When a threshold-triggered cleanup was last queued, RFC 3339.
    pub last_cleanup_triggered_at: Option<String>,
}

impl From<server_health::Model> for ServerHealthResponse {
    fn from(m: server_health::Model) -> Self {
        Self {
            server_id: m.server_id,
            is_reachable: m.is_reachable,
            is_usable: m.is_usable,
            unreachable_count: m.unreachable_count,
            unreachable_threshold: m.unreachable_threshold,
            unreachable_since: m.unreachable_since.map(fmt_ts),
            unreachable_alert_sent: m.unreachable_alert_sent,
            last_reachability_error: m.last_reachability_error,
            last_reachability_checked_at: m.last_reachability_checked_at.map(fmt_ts),
            reachability_check_interval_secs: m.reachability_check_interval_secs,
            disk_usage_percent: m.disk_usage_percent,
            disk_mount: m.disk_mount,
            disk_alert_threshold: m.disk_alert_threshold,
            disk_alert_active: m.disk_alert_active,
            last_disk_alert_at: m.last_disk_alert_at.map(fmt_ts),
            last_disk_checked_at: m.last_disk_checked_at.map(fmt_ts),
            disk_check_interval_secs: m.disk_check_interval_secs,
            docker_cleanup_threshold: m.docker_cleanup_threshold,
            auto_cleanup_on_threshold: m.auto_cleanup_on_threshold,
            force_docker_cleanup: m.force_docker_cleanup,
            delete_unused_volumes: m.delete_unused_volumes,
            delete_unused_networks: m.delete_unused_networks,
            last_cleanup_triggered_at: m.last_cleanup_triggered_at.map(fmt_ts),
        }
    }
}

/// Request body for `PUT /servers/{id}/health`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateServerHealthRequest {
    /// Consecutive failed reachability probes before marking unreachable (`1..=20`).
    pub unreachable_threshold: Option<i32>,
    /// Seconds between periodic reachability checks (`15..=86400`).
    pub reachability_check_interval_secs: Option<i32>,
    /// Mount path checked for disk usage (absolute POSIX path, e.g. `"/"`).
    pub disk_mount: Option<String>,
    /// Disk usage percentage at or above which a high-disk alert fires (`1..=100`).
    pub disk_alert_threshold: Option<i32>,
    /// Seconds between periodic disk checks (`15..=86400`).
    pub disk_check_interval_secs: Option<i32>,
    /// Disk usage percentage at or above which Docker cleanup runs (`1..=100`).
    pub docker_cleanup_threshold: Option<i32>,
    /// Whether crossing `docker_cleanup_threshold` automatically queues cleanup.
    pub auto_cleanup_on_threshold: Option<bool>,
    /// Whether scheduled nightly cleanup runs even below `docker_cleanup_threshold`.
    pub force_docker_cleanup: Option<bool>,
    /// Whether automatic/scheduled cleanup prunes unused Docker volumes.
    pub delete_unused_volumes: Option<bool>,
    /// Whether automatic/scheduled cleanup prunes unused Docker networks.
    pub delete_unused_networks: Option<bool>,
}

/// Response body for `POST /servers/{id}/health/check`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerHealthCheckResponse {
    /// Updated server health state after the check.
    pub health: ServerHealthResponse,
    /// `"unreachable"` or `"recovered"` if a reachability alert was emitted.
    pub reachability_alert_sent: Option<&'static str>,
    /// `true` if a high-disk alert was emitted during this check.
    pub disk_alert_sent: bool,
    /// Queued cleanup job id when disk usage triggered automatic cleanup.
    pub cleanup_job_id: Option<String>,
}

/// Query parameters for `GET /servers/{id}/cleanup-executions`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct CleanupExecutionsQuery {
    /// Maximum number of history rows to return (default 50, max 200).
    pub limit: Option<u64>,
}

/// One recorded Docker cleanup run (`GET /servers/{id}/cleanup-executions`).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CleanupExecutionResponse {
    /// Execution record ID.
    pub id: String,
    /// Server id, or `"local"`.
    pub server_id: String,
    /// Linked queue job ID, when run by a worker.
    pub job_id: Option<String>,
    /// Trigger: `"schedule"`, `"threshold"`, or `"manual"`.
    pub trigger: String,
    /// Status: `"running"`, `"success"`, or `"failed"`.
    pub status: String,
    /// Disk usage percentage before cleanup, if measured.
    pub disk_usage_before: Option<i32>,
    /// Disk usage percentage after cleanup, if measured.
    pub disk_usage_after: Option<i32>,
    /// Number of stopped containers removed.
    pub containers_removed: i32,
    /// Number of images removed.
    pub images_removed: i32,
    /// Approximate bytes reclaimed.
    pub bytes_freed: i64,
    /// Summary or failure message.
    pub message: Option<String>,
    /// When the cleanup started, RFC 3339.
    pub started_at: String,
    /// When the cleanup finished, RFC 3339.
    pub finished_at: Option<String>,
}

impl From<docker_cleanup_execution::Model> for CleanupExecutionResponse {
    fn from(m: docker_cleanup_execution::Model) -> Self {
        Self {
            id: m.id,
            server_id: m.server_id,
            job_id: m.job_id,
            trigger: m.trigger,
            status: m.status,
            disk_usage_before: m.disk_usage_before,
            disk_usage_after: m.disk_usage_after,
            containers_removed: m.containers_removed,
            images_removed: m.images_removed,
            bytes_freed: m.bytes_freed,
            message: m.message,
            started_at: fmt_ts(m.started_at),
            finished_at: m.finished_at.map(fmt_ts),
        }
    }
}

/// List wrapper for `GET /servers/{id}/cleanup-executions`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CleanupExecutionsResponse {
    /// Recorded Docker cleanup runs, newest first.
    pub executions: Vec<CleanupExecutionResponse>,
}

/// Optional request body for `POST /servers/{id}/cleanup`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunServerCleanupRequest {
    /// Whether to prune dangling images (default `true`).
    pub prune_dangling: Option<bool>,
    /// Whether to prune unused Docker volumes (defaults to server's setting).
    pub delete_unused_volumes: Option<bool>,
    /// Whether to prune unused Docker networks (defaults to server's setting).
    pub delete_unused_networks: Option<bool>,
}

/// `GET /servers/{id}/health`: read health status, thresholds, and intervals.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/health",
    operation_id = "server_health_get_health",
    tag = "server_health",
    params(("id" = String, Path)),
    responses((status = OK, body = ServerHealthResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_health(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerHealthResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let (canonical_id, _) = resolve_target(&state, &id).await?;
    let row = health_jobs::get_health(&state.db, &canonical_id).await?;
    Ok(Json(ServerHealthResponse::from(row)))
}

/// `PUT /servers/{id}/health`: update reachability, disk, and cleanup settings.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    put,
    path = "/servers/{id}/health",
    operation_id = "server_health_update_health",
    tag = "server_health",
    params(("id" = String, Path)),
    request_body = UpdateServerHealthRequest,
    responses((status = OK, body = ServerHealthResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_health(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateServerHealthRequest>,
) -> Result<Json<ServerHealthResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let (canonical_id, _) = resolve_target(&state, &id).await?;

    let update = health_jobs::ServerHealthConfigUpdate {
        unreachable_threshold: body.unreachable_threshold,
        reachability_check_interval_secs: body.reachability_check_interval_secs,
        disk_mount: body.disk_mount,
        disk_alert_threshold: body.disk_alert_threshold,
        disk_check_interval_secs: body.disk_check_interval_secs,
        docker_cleanup_threshold: body.docker_cleanup_threshold,
        auto_cleanup_on_threshold: body.auto_cleanup_on_threshold,
        force_docker_cleanup: body.force_docker_cleanup,
        delete_unused_volumes: body.delete_unused_volumes,
        delete_unused_networks: body.delete_unused_networks,
    };
    if let Err((field, msg)) = update.validate() {
        return Err(field_validation_error(field, msg));
    }

    let updated = health_jobs::update_health_config(&state.db, &canonical_id, update).await?;
    Ok(Json(ServerHealthResponse::from(updated)))
}

/// `POST /servers/{id}/health/check`: run reachability and disk checks now.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/health/check",
    operation_id = "server_health_check_now",
    tag = "server_health",
    params(("id" = String, Path)),
    responses((status = OK, body = ServerHealthCheckResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_now(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerHealthCheckResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let (_, remote_id) = resolve_target(&state, &id).await?;
    let outcome = health_jobs::check_server_now(&state.db, remote_id.as_deref())
        .await
        .map_err(|e| ApiError::Internal(format!("health check failed: {e}")))?;
    Ok(Json(ServerHealthCheckResponse {
        health: ServerHealthResponse::from(outcome.health),
        reachability_alert_sent: outcome.reachability_alert_sent,
        disk_alert_sent: outcome.disk_alert_sent,
        cleanup_job_id: outcome.cleanup_job_id,
    }))
}

/// `GET /servers/{id}/cleanup-executions`: list recorded Docker cleanup runs.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/cleanup-executions",
    operation_id = "server_health_list_cleanup_executions",
    tag = "server_health",
    params(("id" = String, Path), CleanupExecutionsQuery),
    responses((status = OK, body = CleanupExecutionsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_cleanup_executions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<CleanupExecutionsQuery>,
) -> Result<Json<CleanupExecutionsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let (canonical_id, _) = resolve_target(&state, &id).await?;
    let limit = query.limit.unwrap_or(DEFAULT_EXECUTIONS_LIMIT);
    let rows = cleanup::list_executions(&state.db, &canonical_id, limit).await?;
    Ok(Json(CleanupExecutionsResponse {
        executions: rows.into_iter().map(CleanupExecutionResponse::from).collect(),
    }))
}

/// `POST /servers/{id}/cleanup`: enqueue a manual Docker cleanup job (`202 Accepted`).
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/cleanup",
    operation_id = "server_health_run_cleanup",
    tag = "server_health",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_cleanup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<RunServerCleanupRequest>>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let (canonical_id, _) = resolve_target(&state, &id).await?;

    if cleanup::cleanup_in_flight(&state.db, &canonical_id).await {
        return Err(ApiError::Conflict(format!(
            "a Docker cleanup job is already queued or running for server {canonical_id}"
        )));
    }

    let req = body.map_or_default(|Json(b)| b);
    let health = health_jobs::get_health(&state.db, &canonical_id).await?;
    let prune_dangling = req.prune_dangling.unwrap_or(true);
    let delete_unused_volumes = req.delete_unused_volumes.unwrap_or(health.delete_unused_volumes);
    let delete_unused_networks =
        req.delete_unused_networks.unwrap_or(health.delete_unused_networks);

    let job_id = cleanup::enqueue_manual_cleanup(
        &state.db,
        &canonical_id,
        prune_dangling,
        delete_unused_volumes,
        delete_unused_networks,
        actor_of(&auth),
    )
    .await
    .map_err(ApiError::from)?;

    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": job_id,
            "server_id": canonical_id,
            "status": "queued",
        })),
    ))
}
