//! LibSQL database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for LibSQL resources.
#[derive(Debug, Serialize)]
pub struct LibsqlResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub database_user: String,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::libsql::Model> for LibsqlResponse {
    fn from(m: oxploy_infra::db::entities::libsql::Model) -> Self {
        Self {
            id: m.libsql_id,
            name: m.name,
            app_name: m.app_name,
            database_user: m.database_user,
            docker_image: m.docker_image,
            application_status: serde_json::to_string(&m.application_status).unwrap_or_default(),
            environment_id: m.environment_id,
            server_id: m.server_id,
            created_at: m.created_at,
        }
    }
}

/// List all LibSQL services.
pub async fn list_libsql(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<LibsqlResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_libsql(&state.db).await?;
    Ok(Json(items.into_iter().map(LibsqlResponse::from).collect()))
}

/// Request body for creating a LibSQL service.
#[derive(Debug, Deserialize)]
pub struct CreateLibsqlRequest {
    pub name: String,
    pub app_name: String,
    pub database_user: String,
    pub database_password: String,
    pub docker_image: Option<String>,
    pub environment_id: String,
}

/// Create a new LibSQL service.
pub async fn create_libsql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateLibsqlRequest>,
) -> Result<Json<LibsqlResponse>, ApiError> {
    let docker_image = body
        .docker_image
        .unwrap_or_else(|| "ghcr.io/tursodatabase/libsql-server:latest".to_string());
    let item = oxploy_infra::db::services::infra::create_libsql(
        &state.db,
        body.name,
        body.app_name,
        body.database_user,
        body.database_password,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(LibsqlResponse::from(item)))
}

/// Get a LibSQL service by ID.
pub async fn get_libsql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<LibsqlResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    Ok(Json(LibsqlResponse::from(item)))
}

/// Delete a LibSQL service by ID.
pub async fn delete_libsql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_libsql(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a LibSQL service.
pub async fn deploy_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a LibSQL service.
pub async fn stop_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a LibSQL service.
pub async fn start_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a LibSQL service.
pub async fn save_environment_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a LibSQL service.
pub async fn save_connection_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a LibSQL service.
pub async fn change_status_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a LibSQL service.
pub async fn stats_libsql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
