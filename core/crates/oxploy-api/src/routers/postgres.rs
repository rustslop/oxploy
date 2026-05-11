//! PostgreSQL database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for Postgres resources.
#[derive(Debug, Serialize)]
pub struct PostgresResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub database_name: String,
    pub database_user: String,
    pub description: Option<String>,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::postgres::Model> for PostgresResponse {
    fn from(m: oxploy_infra::db::entities::postgres::Model) -> Self {
        Self {
            id: m.postgres_id,
            name: m.name,
            app_name: m.app_name,
            database_name: m.database_name,
            database_user: m.database_user,
            description: m.description,
            docker_image: m.docker_image,
            application_status: serde_json::to_string(&m.application_status).unwrap_or_default(),
            environment_id: m.environment_id,
            server_id: m.server_id,
            created_at: m.created_at,
        }
    }
}

/// List all Postgres services.
pub async fn list_postgres(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<PostgresResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_postgres(&state.db).await?;
    Ok(Json(items.into_iter().map(PostgresResponse::from).collect()))
}

/// Request body for creating a Postgres service.
#[derive(Debug, Deserialize)]
pub struct CreatePostgresRequest {
    pub name: String,
    pub app_name: String,
    pub database_name: String,
    pub database_user: String,
    pub database_password: String,
    pub description: Option<String>,
    pub docker_image: Option<String>,
    pub environment_id: String,
}

/// Create a new Postgres service.
pub async fn create_postgres(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePostgresRequest>,
) -> Result<Json<PostgresResponse>, ApiError> {
    let docker_image = body.docker_image.unwrap_or_else(|| "postgres:16-alpine".to_string());
    let item = oxploy_infra::db::services::infra::create_postgres(
        &state.db,
        body.name,
        body.app_name,
        body.database_name,
        body.database_user,
        body.database_password,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(PostgresResponse::from(item)))
}

/// Get a Postgres service by ID.
pub async fn get_postgres(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PostgresResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    Ok(Json(PostgresResponse::from(item)))
}

/// Delete a Postgres service by ID.
pub async fn delete_postgres(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_postgres(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a Postgres service.
pub async fn deploy_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a Postgres service.
pub async fn stop_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a Postgres service.
pub async fn start_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a Postgres service.
pub async fn save_environment_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a Postgres service.
pub async fn save_connection_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a Postgres service.
pub async fn change_status_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a Postgres service.
pub async fn stats_postgres(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
