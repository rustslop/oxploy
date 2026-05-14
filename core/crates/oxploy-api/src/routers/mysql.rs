//! MySQL database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, Query, State}, Json};
use garde::Validate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use crate::crypto;
use crate::error::ApiError;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::ApplicationStatus;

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
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MysqlResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::mysql::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<MysqlResponse> = result.data.into_iter().map(MysqlResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a MySQL service.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateMysqlRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_user: String,
    #[garde(length(min = 1, max = 255))]
    pub database_password: String,
    #[garde(length(min = 1, max = 255))]
    pub database_root_password: String,
    #[garde(length(max = 1000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
}

/// Create a new MySQL service.
pub async fn create_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMysqlRequest>,
) -> Result<Json<MysqlResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    body.validate()?;
    let docker_image = body.docker_image.unwrap_or_else(|| "mysql:8".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let enc_root_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_root_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_mysql(
        &state.db,
        body.name,
        body.app_name,
        body.database_name,
        body.database_user,
        enc_pw,
        enc_root_pw,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(MysqlResponse::from(item)))
}

/// Get a MySQL service by ID.
pub async fn get_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MysqlResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;
    Ok(Json(MysqlResponse::from(item)))
}

/// Delete a MySQL service by ID.
pub async fn delete_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    oxploy_infra::db::services::infra::delete_mysql(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a MySQL service.
pub async fn deploy_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;

    oxploy_infra::db::services::infra::update_mysql_status(&state.db, &id, ApplicationStatus::Running).await?;

    state.docker.pull_image_blocking(&item.docker_image).await?;

    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("MYSQL_DATABASE".into(), item.database_name.clone());
    env.insert("MYSQL_USER".into(), item.database_user.clone());
    let db_password = crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("MYSQL_PASSWORD".into(), db_password);
    let db_root_password = crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_root_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("MYSQL_ROOT_PASSWORD".into(), db_root_password);
    if let Some(ref extra_env) = item.env {
        for line in extra_env.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    let mut labels: HashMap<String, String> = HashMap::new();
    labels.insert("com.oxploy.type".into(), "mysql".into());
    labels.insert("com.oxploy.serviceId".into(), id.clone());

    match state
        .docker
        .create_and_start(&item.app_name, &item.docker_image, env.clone(), labels.clone())
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_mysql_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "MySQL deployed",
                "container_id": container_id,
            })))
        }
        Err(_) => {
            state.docker.remove_container(&item.app_name, true).await?;
            state
                .docker
                .create_and_start(&item.app_name, &item.docker_image, env, labels)
                .await?;
            oxploy_infra::db::services::infra::update_mysql_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "MySQL redeployed"})))
        }
    }
}

/// Stop a MySQL service.
pub async fn stop_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;

    state.docker.stop_container(&item.app_name, Some(30)).await?;
    oxploy_infra::db::services::infra::update_mysql_status(&state.db, &id, ApplicationStatus::Idle).await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "MySQL stopped"})))
}

/// Start a MySQL service.
pub async fn start_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;

    state.docker.start_container_by_name(&item.app_name).await?;
    oxploy_infra::db::services::infra::update_mysql_status(&state.db, &id, ApplicationStatus::Done).await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "MySQL started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a MySQL service.
pub async fn save_environment_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_mysql_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a MySQL service.
pub async fn save_connection_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_mysql_external_port(&state.db, &id, body.external_port).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// Request body for changing the application status.
#[derive(Debug, Deserialize)]
pub struct ChangeStatusRequest {
    pub application_status: String,
}

/// Change status of a MySQL service.
pub async fn change_status_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeStatusRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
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
    oxploy_infra::db::services::infra::update_mysql_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a MySQL service.
pub async fn stats_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mysql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;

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
