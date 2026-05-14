//! PostgreSQL database service endpoints.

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
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PostgresResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::postgres::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<PostgresResponse> = result.data.into_iter().map(PostgresResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a Postgres service.
#[derive(Debug, Deserialize, Validate)]
pub struct CreatePostgresRequest {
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
    #[garde(length(max = 1000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
}

/// Create a new Postgres service.
pub async fn create_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePostgresRequest>,
) -> Result<Json<PostgresResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    body.validate()?;
    let docker_image = body.docker_image.unwrap_or_else(|| "postgres:16-alpine".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_postgres(
        &state.db,
        body.name,
        body.app_name,
        body.database_name,
        body.database_user,
        enc_pw,
        docker_image,
        body.environment_id,
    )
    .await?;
    Ok(Json(PostgresResponse::from(item)))
}

/// Get a Postgres service by ID.
pub async fn get_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PostgresResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    Ok(Json(PostgresResponse::from(item)))
}

/// Delete a Postgres service by ID.
pub async fn delete_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    oxploy_infra::db::services::infra::delete_postgres(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a Postgres service.
///
/// Pulls the Docker image, creates (or updates) the container with the
/// appropriate database environment variables, and sets status to "done".
pub async fn deploy_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    // Mark as running.
    oxploy_infra::db::services::infra::update_postgres_status(&state.db, &id, ApplicationStatus::Running).await?;

    // Pull the image.
    state.docker.pull_image_blocking(&item.docker_image).await?;

    // Build environment map for the container.
    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("POSTGRES_DB".into(), item.database_name.clone());
    env.insert("POSTGRES_USER".into(), item.database_user.clone());
    let db_password = crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("POSTGRES_PASSWORD".into(), db_password);
    if let Some(ref extra_env) = item.env {
        for line in extra_env.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    let mut labels: HashMap<String, String> = HashMap::new();
    labels.insert("com.oxploy.type".into(), "postgres".into());
    labels.insert("com.oxploy.serviceId".into(), id.clone());

    // Try to create; if it already exists (conflict), remove and re-create.
    match state
        .docker
        .create_and_start(&item.app_name, &item.docker_image, env.clone(), labels.clone())
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_postgres_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "Postgres deployed",
                "container_id": container_id,
            })))
        }
        Err(_) => {
            // Container likely already exists -- remove and re-create.
            state.docker.remove_container(&item.app_name, true).await?;
            state
                .docker
                .create_and_start(&item.app_name, &item.docker_image, env, labels)
                .await?;
            oxploy_infra::db::services::infra::update_postgres_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "Postgres redeployed"})))
        }
    }
}

/// Stop a Postgres service.
pub async fn stop_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    state
        .docker
        .stop_container(&item.app_name, Some(30))
        .await?;
    oxploy_infra::db::services::infra::update_postgres_status(&state.db, &id, ApplicationStatus::Idle).await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Postgres stopped"})))
}

/// Start a Postgres service.
pub async fn start_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    state
        .docker
        .start_container_by_name(&item.app_name)
        .await?;
    oxploy_infra::db::services::infra::update_postgres_status(&state.db, &id, ApplicationStatus::Done).await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Postgres started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a Postgres service.
pub async fn save_environment_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_postgres_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a Postgres service.
pub async fn save_connection_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_postgres_external_port(&state.db, &id, body.external_port).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// Request body for changing the application status.
#[derive(Debug, Deserialize)]
pub struct ChangeStatusRequest {
    pub application_status: String,
}

/// Change status of a Postgres service.
pub async fn change_status_postgres(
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
    oxploy_infra::db::services::infra::update_postgres_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a Postgres service.
///
/// Returns a single snapshot of container resource usage (CPU, memory, network I/O).
pub async fn stats_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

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
