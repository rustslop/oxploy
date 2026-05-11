//! MariaDB database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for MariaDB resources.
#[derive(Debug, Serialize)]
pub struct MariadbResponse {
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

impl From<oxploy_infra::db::entities::mariadb::Model> for MariadbResponse {
    fn from(m: oxploy_infra::db::entities::mariadb::Model) -> Self {
        Self {
            id: m.mariadb_id,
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

/// List all MariaDB services.
pub async fn list_mariadb(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<MariadbResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_mariadb(&state.db).await?;
    Ok(Json(items.into_iter().map(MariadbResponse::from).collect()))
}

/// Request body for creating a MariaDB service.
#[derive(Debug, Deserialize)]
pub struct CreateMariadbRequest {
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

/// Create a new MariaDB service.
pub async fn create_mariadb(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMariadbRequest>,
) -> Result<Json<MariadbResponse>, ApiError> {
    let docker_image = body.docker_image.unwrap_or_else(|| "mariadb:11".to_string());
    let item = oxploy_infra::db::services::infra::create_mariadb(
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
    Ok(Json(MariadbResponse::from(item)))
}

/// Get a MariaDB service by ID.
pub async fn get_mariadb(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MariadbResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    Ok(Json(MariadbResponse::from(item)))
}

/// Delete a MariaDB service by ID.
pub async fn delete_mariadb(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_mariadb(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a MariaDB service.
pub async fn deploy_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a MariaDB service.
pub async fn stop_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a MariaDB service.
pub async fn start_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a MariaDB service.
pub async fn save_environment_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a MariaDB service.
pub async fn save_connection_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a MariaDB service.
pub async fn change_status_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a MariaDB service.
pub async fn stats_mariadb(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
