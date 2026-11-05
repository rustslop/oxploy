//! Redis database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::ApplicationStatus;
use sea_orm::{ActiveModelTrait, Set};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::instrument;

/// Container path of the engine's data directory (databases-backups task 1:
/// the `{app}-data` named volume is bound here so data survives redeploys).
const DATA_VOLUME_PATH: &str = "/data";

/// Container-internal listen port (databases-backups task 6: publish target
/// when an external port is configured).
const INTERNAL_PORT: u16 = 6379;

/// Response for Redis resources.
#[derive(Debug, Serialize)]
pub struct RedisResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::redis::Model> for RedisResponse {
    fn from(m: oxploy_infra::db::entities::redis::Model) -> Self {
        Self {
            id: m.redis_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            docker_image: m.docker_image,
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            environment_id: m.environment_id,
            server_id: m.server_id,
            created_at: m.created_at,
        }
    }
}

/// List all Redis services.
#[instrument(skip_all)]
pub async fn list_redis(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<RedisResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Redis)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::redis::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<RedisResponse> = result.data.into_iter().map(RedisResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a Redis service.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateRedisRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_password: String,
    #[garde(length(max = 1000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
}

/// Create a new Redis service.
#[instrument(skip_all)]
pub async fn create_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRedisRequest>,
) -> Result<Json<RedisResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Redis)?;
    body.validate()?;
    let docker_image = body.docker_image.unwrap_or_else(|| "redis:7-alpine".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_redis(
        &state.db,
        body.name,
        body.app_name,
        enc_pw,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(RedisResponse::from(item)))
}

/// Get a Redis service by ID.
#[instrument(skip_all)]
pub async fn get_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RedisResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Redis)?;
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    Ok(Json(RedisResponse::from(item)))
}

/// Delete a Redis service by ID.
///
/// J-4 fix (run 6): tear down the deployed engine container (named
/// `{app_name}`) before deleting the row — a plain row delete leaked the
/// running container on `oxploy-network`.
#[instrument(skip_all)]
pub async fn delete_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Redis)?;
    // Missing row → 404 (delete-consistency convention: every DB-row delete
    // handler in the routers returns 404 problem+json on a missing id —
    // none return ok:true-on-missing).
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    crate::routers::remove_engine_container(&state.docker, &item.app_name).await;
    oxploy_infra::db::services::infra::delete_redis(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a Redis service.
#[instrument(skip_all)]
pub async fn deploy_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Redis)?;
    deploy_redis_impl(&state, &id).await
}

/// Shared deploy implementation used by both the synchronous deploy endpoint
/// and the deploy-with-logs background job (wiring-fixes task 8).
async fn deploy_redis_impl(
    state: &AppState,
    id: &str,
) -> Result<Json<serde_json::Value>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    oxploy_infra::db::services::infra::update_redis_status(
        &state.db,
        id,
        ApplicationStatus::Running,
    )
    .await?;

    state.docker.pull_image_blocking(&item.docker_image).await?;

    let mut env: HashMap<String, String> = HashMap::new();
    let db_password =
        crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let redis_cmd = redis_server_command(&db_password, item.args.as_ref());
    env.insert("REDIS_PASSWORD".into(), db_password);
    if let Some(ref extra_env) = item.env {
        for line in extra_env.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    let mut labels: HashMap<String, String> = HashMap::new();
    labels.insert("com.oxploy.type".into(), "redis".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    // databases-backups task 1/6: bind the persistent data volume, attach
    // the shared oxploy-network (so app -> DB DNS resolves), and publish
    // the external port on the host when one is configured.
    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map(|p| vec![(p, INTERNAL_PORT, "tcp")])
        .unwrap_or_default();
    let binds = vec![format!("{}-data:{DATA_VOLUME_PATH}", item.app_name)];
    #[allow(clippy::redundant_clone)]
    match state
        .docker
        .create_and_start_full(
            &item.app_name,
            &item.docker_image,
            env.clone(),
            labels.clone(),
            binds,
            port_bindings.clone(),
            Some(oxploy_domain::compose::OXPLOY_NETWORK),
            None,
            redis_cmd.clone(),
        )
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_redis_status(
                &state.db,
                id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "Redis deployed",
                "container_id": container_id,
            })))
        }
        Err(e) => {
            // Only remove+recreate on an explicit name conflict (409); any
            // other error surfaces instead of blindly deleting a
            // possibly-healthy container (wiring-fixes task 8).
            let is_conflict = matches!(
                &e,
                oxploy_infra::error::InfraError::Docker(
                    bollard::errors::Error::DockerResponseServerError { status_code: 409, .. }
                )
            );
            if !is_conflict {
                oxploy_infra::db::services::infra::update_redis_status(
                    &state.db,
                    id,
                    ApplicationStatus::Error,
                )
                .await?;
                return Err(ApiError::Upstream(format!("failed to deploy Redis container: {e}")));
            }
            state.docker.remove_container(&item.app_name, true).await?;
            state
                .docker
                .create_and_start_full(
                    &item.app_name,
                    &item.docker_image,
                    env,
                    labels,
                    vec![format!("{}-data:{DATA_VOLUME_PATH}", item.app_name)],
                    port_bindings,
                    Some(oxploy_domain::compose::OXPLOY_NETWORK),
                    None,
                    redis_cmd.clone(),
                )
                .await?;
            oxploy_infra::db::services::infra::update_redis_status(
                &state.db,
                id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "Redis redeployed"})))
        }
    }
}

/// The command that makes Redis enforce its stored password.
///
/// The official image ignores `REDIS_PASSWORD`. With only that set, anyone on
/// the network could read and write with no password. Stored extra args follow.
fn redis_server_command(password: &str, args: Option<&serde_json::Value>) -> Vec<String> {
    let mut cmd = vec!["redis-server".to_owned(), "--requirepass".to_owned(), password.to_owned()];
    if let Some(serde_json::Value::Array(extra)) = args {
        cmd.extend(extra.iter().filter_map(|v| v.as_str().map(str::to_owned)));
    }
    cmd
}

/// Stop a Redis service.
#[instrument(skip_all)]
pub async fn stop_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Redis)?;
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    state.docker.stop_container(&item.app_name, Some(30)).await?;
    oxploy_infra::db::services::infra::update_redis_status(&state.db, &id, ApplicationStatus::Idle)
        .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Redis stopped"})))
}

/// Start a Redis service.
#[instrument(skip_all)]
pub async fn start_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Redis)?;
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    state.docker.start_container_by_name(&item.app_name).await?;
    oxploy_infra::db::services::infra::update_redis_status(&state.db, &id, ApplicationStatus::Done)
        .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Redis started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a Redis service.
#[instrument(skip_all)]
pub async fn save_environment_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Redis)?;
    oxploy_infra::db::services::infra::update_redis_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a Redis service.
#[instrument(skip_all)]
pub async fn save_connection_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Redis)?;
    // databases-backups task 6 (upstream postgres.ts:195-227): validate the
    // port range, reject ports already published by an application, then
    // redeploy so the published port actually takes effect.
    if let Some(port) = body.external_port
        && !(1..=65535).contains(&port)
    {
        return Err(ApiError::BadRequest(format!(
            "external port {port} must be between 1 and 65535"
        )));
    }
    if let Some(port) = body.external_port {
        use oxploy_infra::db::entities::port;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        let in_use = port::Entity::find()
            .filter(port::Column::PublishedPort.eq(port))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("port conflict check failed: {e}")))?;
        if in_use.is_some() {
            return Err(ApiError::BadRequest(format!("port {port} is already in use")));
        }
    }
    oxploy_infra::db::services::infra::update_redis_external_port(
        &state.db,
        &id,
        body.external_port,
    )
    .await?;
    if body.external_port.is_some() {
        let _ = deploy_redis_impl(&state, &id).await?;
    }
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// Request body for changing the application status.
#[derive(Debug, Deserialize)]
pub struct ChangeStatusRequest {
    pub application_status: String,
}

/// Change status of a Redis service.
#[instrument(skip_all)]
pub async fn change_status_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeStatusRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Redis)?;
    let status = match body.application_status.as_str() {
        "idle" => ApplicationStatus::Idle,
        "running" => ApplicationStatus::Running,
        "done" => ApplicationStatus::Done,
        "error" => ApplicationStatus::Error,
        other => {
            return Err(ApiError::BadRequest(format!(
                "Invalid status '{other}'. Must be one of: idle, running, done, error"
            )));
        }
    };
    oxploy_infra::db::services::infra::update_redis_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a Redis service.
#[instrument(skip_all)]
pub async fn stats_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Redis)?;
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    use futures::StreamExt;
    let mut stream = state.docker.stats(&item.app_name);
    if let Some(result) = stream.next().await {
        let stats = result.map_err(|e| ApiError::Upstream(format!("Failed to get stats: {e}")))?;
        let json = serde_json::to_value(&stats)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize stats: {e}")))?;
        Ok(Json(json))
    } else {
        Ok(Json(serde_json::json!({"status": "ok", "message": "No stats available"})))
    }
}

// ---------------------------------------------------------------------------
// Lifecycle operations
// ---------------------------------------------------------------------------

/// Deploy redis with log streaming (creates deployment record + spawns deploy).
#[instrument(skip_all)]
pub async fn deploy_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("redis-deploy-{}", db_entry.app_name),
        format!("{}/deployments/redis-{id}/log", state.config.data_dir.trim_end_matches('/')),
        None,
        None,
    )
    .await?;

    let bg_state = state.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name = db_entry.app_name.clone();
    let deploy_id = id.clone();
    tokio::spawn(async move {
        event_bus
            .broadcast(format!(
                "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
            ))
            .await;

        match deploy_redis_impl(&bg_state, &deploy_id).await {
            Ok(_) => {
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &bg_state.db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Done,
                )
                .await;
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
                    ))
                    .await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = ?e, "redis deploy-with-logs failed");
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &bg_state.db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                )
                .await;
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_error\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\",\"error\":\"{e:?}\"}}"
                    ))
                    .await;
            }
        }
    });

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Change the database password.
#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub new_password: String,
}

#[instrument(skip_all)]
pub async fn change_password(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    // Redis: update requirepass via CONFIG SET, then persist. The password
    // is single-quote shell-escaped so no metacharacter can inject commands.
    let container = &existing.app_name;
    // The server enforces its password, so the change must authenticate with
    // the current one. A restart gets the new one from the stored value.
    let current =
        crypto::decrypt_value(state.encryption_key.as_deref(), &existing.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let config_cmd = format!(
        "REDISCLI_AUTH={} redis-cli CONFIG SET requirepass {}",
        super::sh_quote(&current),
        super::sh_quote(&body.new_password)
    );
    let result = state.docker.exec_in_container(container, "sh", &config_cmd).await;
    match result {
        Ok(exec_result) if exec_result.exit_code == 0 => {
            tracing::info!(container, "redis password changed in running container");
        }
        Ok(exec_result) => {
            tracing::warn!(container, exit_code = exec_result.exit_code, stderr = %exec_result.stderr, "CONFIG SET failed, password will apply on next rebuild");
        }
        Err(e) => {
            tracing::warn!(container, error = %e, "could not exec into container, password will apply on next rebuild");
        }
    }

    let mut active: oxploy_infra::db::entities::redis::ActiveModel = existing.into();
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.new_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    active.database_password = Set(enc_pw);
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update password: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Rebuild the redis container (remove and redeploy).
#[instrument(skip_all)]
pub async fn rebuild(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    let _ = state.docker.stop_container(&db_entry.app_name, Some(5)).await;
    let _ = state.docker.remove_container(&db_entry.app_name, true).await;
    deploy_redis(auth, State(state), Path(id)).await
}

/// Reload the redis (stop then start the container).
#[instrument(skip_all)]
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    state
        .docker
        .stop_container(&db_entry.app_name, Some(10))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to stop redis: {e}")))?;
    state
        .docker
        .start_container_by_name(&db_entry.app_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to start redis: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read redis container logs.
#[derive(Debug, Deserialize)]
pub struct ReadLogsParams {
    #[serde(default = "default_tail")]
    pub tail: u64,
    /// Only return log lines emitted after this UNIX timestamp
    /// (databases-backups task 8; upstream postgres.ts `since` param).
    pub since: Option<i64>,
    /// Case-insensitive substring filter (upstream `search` param).
    pub search: Option<String>,
}

fn default_tail() -> u64 {
    100
}

#[instrument(skip_all)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ReadLogsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    let log_stream =
        state.docker.container_logs_once(&db_entry.app_name, params.tail, params.since);
    use futures::StreamExt;
    let logs: Vec<String> = log_stream
        .filter_map(|item| async move {
            match item {
                Ok(lo) => Some(lo.to_string()),
                Err(_) => None,
            }
        })
        .take(500)
        .collect()
        .await;
    let mut logs = logs.join("");
    // databases-backups task 8: case-insensitive search filter.
    if let Some(term) = params.search.as_deref().filter(|t| !t.is_empty()) {
        let lower = term.to_lowercase();
        logs = logs
            .lines()
            .filter(|l| l.to_lowercase().contains(&lower))
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(Json(serde_json::json!({ "logs": logs })))
}

/// Move the redis to a different environment.
#[derive(Debug, Deserialize)]
pub struct MoveDatabaseRequest {
    pub target_environment_id: String,
}

#[instrument(skip_all)]
pub async fn move_database(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveDatabaseRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    let mut active: oxploy_infra::db::entities::redis::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to move database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Search redis databases.
#[derive(Debug, Deserialize)]
pub struct SearchParams {
    pub q: Option<String>,
}

#[instrument(skip_all)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let all = oxploy_infra::db::services::infra::find_all_redis(&state.db).await?;
    let filtered: Vec<_> = if let Some(ref q) = params.q {
        all.into_iter().filter(|d| d.name.contains(q) || d.app_name.contains(q)).collect()
    } else {
        all
    };
    let items: Vec<RedisResponse> = filtered.into_iter().map(RedisResponse::from).collect();
    let total = items.len();
    Ok(Json(serde_json::json!({"items": items, "total": total})))
}

// ---------------------------------------------------------------------------
// Update mutation (databases-backups task 7; upstream postgres.ts:395)
// ---------------------------------------------------------------------------

/// Request body for updating a Redis service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRedisRequest {
    /// Docker image to run.
    pub docker_image: Option<String>,
    /// Free-form description.
    pub description: Option<String>,
    /// Container entrypoint override.
    pub command: Option<String>,
    /// Extra container args.
    pub args: Option<Vec<String>>,
    /// Soft memory reservation (Docker format, e.g. "256m").
    pub memory_reservation: Option<String>,
    /// Hard memory limit (Docker format, e.g. "512m").
    pub memory_limit: Option<String>,
    /// Soft CPU reservation (e.g. "0.25").
    pub cpu_reservation: Option<String>,
    /// Hard CPU limit (e.g. "0.50").
    pub cpu_limit: Option<String>,
    /// Redeploy after persisting the changes.
    #[serde(default)]
    pub redeploy: bool,
}

/// Update a Redis service (image, database, resources) and optionally
/// redeploy so the changes take effect.
#[instrument(skip_all)]
pub async fn update_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRedisRequest>,
) -> Result<Json<RedisResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    let mut active: oxploy_infra::db::entities::redis::ActiveModel = existing.into();
    if let Some(v) = body.docker_image {
        active.docker_image = sea_orm::Set(v);
    }
    if let Some(v) = body.description {
        active.description = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.command {
        active.command = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.args {
        active.args = sea_orm::Set(Some(serde_json::json!(v)));
    }
    if let Some(v) = body.memory_reservation {
        active.memory_reservation = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.memory_limit {
        active.memory_limit = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.cpu_reservation {
        active.cpu_reservation = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.cpu_limit {
        active.cpu_limit = sea_orm::Set(Some(v));
    }
    let updated = sea_orm::ActiveModelTrait::update(active, &state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update redis: {e}")))?;
    if body.redeploy {
        let _ = deploy_redis_impl(&state, &id).await?;
    }
    Ok(Json(RedisResponse::from(updated)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// Regression (P00.S09): only `REDIS_PASSWORD` was set, and the official
    /// image ignores it. `redis-cli ping` answered `PONG` with no password.
    #[test]
    fn redis_command_enforces_the_password() {
        assert_eq!(
            redis_server_command("s3cret", None),
            vec!["redis-server", "--requirepass", "s3cret"]
        );
    }

    #[test]
    fn redis_command_keeps_stored_extra_args() {
        let args = serde_json::json!(["--appendonly", "yes"]);
        assert_eq!(
            redis_server_command("p", Some(&args)),
            vec!["redis-server", "--requirepass", "p", "--appendonly", "yes"]
        );
    }

    // ---------- RedisResponse ----------

    #[test]
    fn redis_response_serialize() {
        let resp = RedisResponse {
            id: "redis-01".into(),
            name: "my-redis".into(),
            app_name: "my-redis-app".into(),
            description: Some("Production cache".into()),
            docker_image: "redis:7-alpine".into(),
            application_status: "done".into(),
            environment_id: "env-01".into(),
            server_id: Some("srv-01".into()),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert_eq!(val["id"], "redis-01");
        assert_eq!(val["name"], "my-redis");
        assert_eq!(val["app_name"], "my-redis-app");
        assert_eq!(val["description"], "Production cache");
        assert_eq!(val["docker_image"], "redis:7-alpine");
        assert_eq!(val["application_status"], "done");
        assert_eq!(val["environment_id"], "env-01");
        assert_eq!(val["server_id"], "srv-01");
        assert_eq!(val["created_at"], "2025-01-01T00:00:00Z");
    }

    #[test]
    fn redis_response_serialize_none_fields() {
        let resp = RedisResponse {
            id: "redis-02".into(),
            name: "redis".into(),
            app_name: "redis-app".into(),
            description: None,
            docker_image: "redis:7-alpine".into(),
            application_status: "idle".into(),
            environment_id: "env-02".into(),
            server_id: None,
            created_at: "2025-06-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert!(val["description"].is_null());
        assert!(val["server_id"].is_null());
    }

    // ---------- CreateRedisRequest ----------

    #[test]
    fn create_redis_request_deserialize_valid() {
        let json = r#"{
            "name": "my-redis",
            "app_name": "my-redis-app",
            "database_password": "secret123",
            "description": "A cache",
            "docker_image": "redis:7-alpine",
            "environment_id": "env-01"
        }"#;
        let req: CreateRedisRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "my-redis");
        assert_eq!(req.app_name, "my-redis-app");
        assert_eq!(req.database_password, "secret123");
        assert_eq!(req.description, Some("A cache".into()));
        assert_eq!(req.docker_image, Some("redis:7-alpine".into()));
        assert_eq!(req.environment_id, "env-01");
    }

    #[test]
    fn create_redis_request_deserialize_minimal() {
        let json = r#"{
            "name": "redis",
            "app_name": "redis-app",
            "database_password": "pw",
            "environment_id": "env-01"
        }"#;
        let req: CreateRedisRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.description, None);
        assert_eq!(req.docker_image, None);
    }

    #[test]
    fn create_redis_request_validate_passes() {
        let req = CreateRedisRequest {
            name: "my-redis".into(),
            app_name: "my-redis-app".into(),
            database_password: "secret123".into(),
            description: Some("A cache".into()),
            docker_image: Some("redis:7-alpine".into()),
            environment_id: "env-01".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_redis_request_validate_empty_name_fails() {
        let req = CreateRedisRequest {
            name: String::new(),
            app_name: "app".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: "env".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_redis_request_validate_name_too_long_fails() {
        let req = CreateRedisRequest {
            name: "a".repeat(256),
            app_name: "app".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: "env".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_redis_request_validate_empty_env_id_fails() {
        let req = CreateRedisRequest {
            name: "redis".into(),
            app_name: "app".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: String::new(),
        };
        assert!(req.validate().is_err());
    }

    // ---------- SaveEnvironmentRequest ----------

    #[test]
    fn save_environment_request_deserialize_with_env() {
        let json = r#"{"env": "KEY=VALUE\nOTHER=VAL2"}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, Some("KEY=VALUE\nOTHER=VAL2".into()));
    }

    #[test]
    fn save_environment_request_deserialize_null_env() {
        let json = r#"{"env": null}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, None);
    }

    #[test]
    fn save_environment_request_deserialize_missing_field() {
        let json = r#"{}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, None);
    }

    // ---------- SaveConnectionRequest ----------

    #[test]
    fn save_connection_request_deserialize_with_port() {
        let json = r#"{"external_port": 6379}"#;
        let req: SaveConnectionRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.external_port, Some(6379));
    }

    #[test]
    fn save_connection_request_deserialize_null_port() {
        let json = r#"{"external_port": null}"#;
        let req: SaveConnectionRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.external_port, None);
    }

    // ---------- ChangeStatusRequest ----------

    #[test]
    fn change_status_request_deserialize() {
        let json = r#"{"application_status": "done"}"#;
        let req: ChangeStatusRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.application_status, "done");
    }

    #[test]
    fn change_status_request_roundtrip() {
        for status in ["idle", "running", "done", "error"] {
            let json = format!(r#"{{"application_status": "{status}"}}"#);
            let req: ChangeStatusRequest = serde_json::from_str(&json).unwrap();
            assert_eq!(req.application_status, status);
        }
    }

    // ---------- ChangePasswordRequest ----------

    #[test]
    fn change_password_request_deserialize() {
        let json = r#"{"new_password": "super-secret"}"#;
        let req: ChangePasswordRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.new_password, "super-secret");
    }

    // ---------- ReadLogsParams ----------

    #[test]
    fn read_logs_params_deserialize_with_tail() {
        let json = r#"{"tail": 50}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 50);
    }

    #[test]
    fn read_logs_params_default_tail() {
        let json = r#"{}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 100);
    }

    // ---------- MoveDatabaseRequest ----------

    #[test]
    fn move_database_request_deserialize() {
        let json = r#"{"target_environment_id": "env-new"}"#;
        let req: MoveDatabaseRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "env-new");
    }

    // ---------- SearchParams ----------

    #[test]
    fn search_params_deserialize_with_query() {
        let json = r#"{"q": "redis"}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, Some("redis".into()));
    }

    #[test]
    fn search_params_deserialize_null_query() {
        let json = r#"{"q": null}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, None);
    }

    #[test]
    fn search_params_deserialize_missing() {
        let json = r#"{}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, None);
    }
}
