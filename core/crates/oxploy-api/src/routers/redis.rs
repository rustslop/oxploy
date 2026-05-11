//! Redis database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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
pub async fn list_redis(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<RedisResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_redis(&state.db).await?;
    Ok(Json(items.into_iter().map(RedisResponse::from).collect()))
}

/// Request body for creating a Redis service.
#[derive(Debug, Deserialize)]
pub struct CreateRedisRequest {
    pub name: String,
    pub app_name: String,
    pub database_password: String,
    pub description: Option<String>,
    pub docker_image: Option<String>,
    pub environment_id: String,
}

/// Create a new Redis service.
pub async fn create_redis(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRedisRequest>,
) -> Result<Json<RedisResponse>, ApiError> {
    let docker_image = body.docker_image.unwrap_or_else(|| "redis:7-alpine".to_string());
    let item = oxploy_infra::db::services::infra::create_redis(
        &state.db,
        body.name,
        body.app_name,
        body.database_password,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(RedisResponse::from(item)))
}

/// Get a Redis service by ID.
pub async fn get_redis(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RedisResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_redis_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redis {id} not found")))?;
    Ok(Json(RedisResponse::from(item)))
}

/// Delete a Redis service by ID.
pub async fn delete_redis(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_redis(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a Redis service.
pub async fn deploy_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a Redis service.
pub async fn stop_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a Redis service.
pub async fn start_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a Redis service.
pub async fn save_environment_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a Redis service.
pub async fn save_connection_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a Redis service.
pub async fn change_status_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a Redis service.
pub async fn stats_redis(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
