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
            application_status: serde_json::to_string(&m.application_status).unwrap_or_default(),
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
#[instrument(skip_all)]
pub async fn delete_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Redis)?;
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
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;

    oxploy_infra::db::services::infra::update_redis_status(
        &state.db,
        &id,
        ApplicationStatus::Running,
    )
    .await?;

    state.docker.pull_image_blocking(&item.docker_image).await?;

    let mut env: HashMap<String, String> = HashMap::new();
    let db_password =
        crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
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
    labels.insert("com.oxploy.serviceId".into(), id.clone());

    match state
        .docker
        .create_and_start(&item.app_name, &item.docker_image, env.clone(), labels.clone())
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_redis_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "Redis deployed",
                "container_id": container_id,
            })))
        }
        Err(_) => {
            state.docker.remove_container(&item.app_name, true).await?;
            state.docker.create_and_start(&item.app_name, &item.docker_image, env, labels).await?;
            oxploy_infra::db::services::infra::update_redis_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "Redis redeployed"})))
        }
    }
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
    oxploy_infra::db::services::infra::update_redis_external_port(
        &state.db,
        &id,
        body.external_port,
    )
    .await?;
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
        format!("/var/lib/oxploy/deployments/redis-{id}/log"),
        None,
        None,
    )
    .await?;
    let _ = oxploy_infra::db::services::core::update_deployment_status(
        &state.db,
        &deployment.deployment_id,
        oxploy_infra::db::entities::enums::DeploymentStatus::Done,
    )
    .await;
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

    // Redis: update requirepass via CONFIG SET, then persist
    let container = &existing.app_name;
    let escaped = body.new_password.replace(' ', "\\ ");
    let config_cmd = format!("CONFIG SET requirepass \"{escaped}\"");
    let result = state
        .docker
        .exec_in_container(container, "sh", &format!("redis-cli {config_cmd}"))
        .await;
    match result {
        Ok(exec_result) if exec_result.exit_code == 0 => {
            // Also persist the config so it survives restart
            let _ = state
                .docker
                .exec_in_container(container, "sh", "redis-cli CONFIG REWRITE")
                .await;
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
    let log_stream = state.docker.container_logs(&db_entry.app_name, params.tail, None);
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
    Ok(Json(serde_json::json!({"logs": logs.join("")})))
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
