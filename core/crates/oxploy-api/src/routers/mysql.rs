//! MySQL database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for MySQL resources.
#[derive(Debug, Serialize)]
pub struct MysqlResponse {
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

impl From<oxploy_infra::db::entities::mysql::Model> for MysqlResponse {
    fn from(m: oxploy_infra::db::entities::mysql::Model) -> Self {
        Self {
            id: m.mysql_id,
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

/// List all MySQL services.
pub async fn list_mysql(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<MysqlResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_mysql(&state.db).await?;
    Ok(Json(items.into_iter().map(MysqlResponse::from).collect()))
}

/// Request body for creating a MySQL service.
#[derive(Debug, Deserialize)]
pub struct CreateMysqlRequest {
    pub name: String,
    pub app_name: String,
    pub database_name: String,
    pub database_user: String,
    pub database_password: String,
    pub database_root_password: String,
    pub description: Option<String>,
    pub docker_image: Option<String>,
    pub environment_id: String,
}

/// Create a new MySQL service.
pub async fn create_mysql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMysqlRequest>,
) -> Result<Json<MysqlResponse>, ApiError> {
    let docker_image = body.docker_image.unwrap_or_else(|| "mysql:8".to_string());
    let item = oxploy_infra::db::services::infra::create_mysql(
        &state.db,
        body.name,
        body.app_name,
        body.database_name,
        body.database_user,
        body.database_password,
        body.database_root_password,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(MysqlResponse::from(item)))
}

/// Get a MySQL service by ID.
pub async fn get_mysql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MysqlResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;
    Ok(Json(MysqlResponse::from(item)))
}

/// Delete a MySQL service by ID.
pub async fn delete_mysql(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_mysql(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a MySQL service.
pub async fn deploy_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a MySQL service.
pub async fn stop_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a MySQL service.
pub async fn start_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a MySQL service.
pub async fn save_environment_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a MySQL service.
pub async fn save_connection_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a MySQL service.
pub async fn change_status_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a MySQL service.
pub async fn stats_mysql(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
