//! MongoDB database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for MongoDB resources.
#[derive(Debug, Serialize)]
pub struct MongoResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub database_user: String,
    pub description: Option<String>,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::mongo::Model> for MongoResponse {
    fn from(m: oxploy_infra::db::entities::mongo::Model) -> Self {
        Self {
            id: m.mongo_id,
            name: m.name,
            app_name: m.app_name,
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

/// List all MongoDB services.
pub async fn list_mongo(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<MongoResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_all_mongo(&state.db).await?;
    Ok(Json(items.into_iter().map(MongoResponse::from).collect()))
}

/// Request body for creating a MongoDB service.
#[derive(Debug, Deserialize)]
pub struct CreateMongoRequest {
    pub name: String,
    pub app_name: String,
    pub database_user: String,
    pub database_password: String,
    pub description: Option<String>,
    pub docker_image: Option<String>,
    pub environment_id: String,
}

/// Create a new MongoDB service.
pub async fn create_mongo(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMongoRequest>,
) -> Result<Json<MongoResponse>, ApiError> {
    let docker_image = body.docker_image.unwrap_or_else(|| "mongo:7".to_string());
    let item = oxploy_infra::db::services::infra::create_mongo(
        &state.db,
        body.name,
        body.app_name,
        body.database_user,
        body.database_password,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(MongoResponse::from(item)))
}

/// Get a MongoDB service by ID.
pub async fn get_mongo(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MongoResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_mongo_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mongo {id} not found")))?;
    Ok(Json(MongoResponse::from(item)))
}

/// Delete a MongoDB service by ID.
pub async fn delete_mongo(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_mongo(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a MongoDB service.
pub async fn deploy_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Stop a MongoDB service.
pub async fn stop_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Start a MongoDB service.
pub async fn start_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save environment variables for a MongoDB service.
pub async fn save_environment_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Save connection details for a MongoDB service.
pub async fn save_connection_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Change status of a MongoDB service.
pub async fn change_status_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}

/// Get stats for a MongoDB service.
pub async fn stats_mongo(
    _auth: AuthUser,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"status": "ok", "message": "Not yet implemented"})))
}
