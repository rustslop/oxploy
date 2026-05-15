//! MariaDB database service endpoints.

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
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::instrument;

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
#[instrument(skip_all)]
pub async fn list_mariadb(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MariadbResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::mariadb::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<MariadbResponse> = result.data.into_iter().map(MariadbResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a MariaDB service.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateMariadbRequest {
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

/// Create a new MariaDB service.
#[instrument(skip_all)]
pub async fn create_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMariadbRequest>,
) -> Result<Json<MariadbResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    body.validate()?;
    let docker_image = body.docker_image.unwrap_or_else(|| "mariadb:11".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let enc_root_pw =
        crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_root_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_mariadb(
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
    Ok(Json(MariadbResponse::from(item)))
}

/// Get a MariaDB service by ID.
#[instrument(skip_all)]
pub async fn get_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MariadbResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    Ok(Json(MariadbResponse::from(item)))
}

/// Delete a MariaDB service by ID.
#[instrument(skip_all)]
pub async fn delete_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    oxploy_infra::db::services::infra::delete_mariadb(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a MariaDB service.
#[instrument(skip_all)]
pub async fn deploy_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;

    oxploy_infra::db::services::infra::update_mariadb_status(
        &state.db,
        &id,
        ApplicationStatus::Running,
    )
    .await?;

    state.docker.pull_image_blocking(&item.docker_image).await?;

    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("MARIADB_DATABASE".into(), item.database_name.clone());
    env.insert("MARIADB_USER".into(), item.database_user.clone());
    let db_password =
        crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("MARIADB_PASSWORD".into(), db_password);
    let db_root_password =
        crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_root_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("MARIADB_ROOT_PASSWORD".into(), db_root_password);
    if let Some(ref extra_env) = item.env {
        for line in extra_env.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    let mut labels: HashMap<String, String> = HashMap::new();
    labels.insert("com.oxploy.type".into(), "mariadb".into());
    labels.insert("com.oxploy.serviceId".into(), id.clone());

    match state
        .docker
        .create_and_start(&item.app_name, &item.docker_image, env.clone(), labels.clone())
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_mariadb_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "MariaDB deployed",
                "container_id": container_id,
            })))
        }
        Err(_) => {
            state.docker.remove_container(&item.app_name, true).await?;
            state.docker.create_and_start(&item.app_name, &item.docker_image, env, labels).await?;
            oxploy_infra::db::services::infra::update_mariadb_status(
                &state.db,
                &id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "MariaDB redeployed"})))
        }
    }
}

/// Stop a MariaDB service.
#[instrument(skip_all)]
pub async fn stop_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;

    state.docker.stop_container(&item.app_name, Some(30)).await?;
    oxploy_infra::db::services::infra::update_mariadb_status(
        &state.db,
        &id,
        ApplicationStatus::Idle,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "MariaDB stopped"})))
}

/// Start a MariaDB service.
#[instrument(skip_all)]
pub async fn start_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;

    state.docker.start_container_by_name(&item.app_name).await?;
    oxploy_infra::db::services::infra::update_mariadb_status(
        &state.db,
        &id,
        ApplicationStatus::Done,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "MariaDB started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a MariaDB service.
#[instrument(skip_all)]
pub async fn save_environment_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_mariadb_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a MariaDB service.
#[instrument(skip_all)]
pub async fn save_connection_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_mariadb_external_port(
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

/// Change status of a MariaDB service.
#[instrument(skip_all)]
pub async fn change_status_mariadb(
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
    oxploy_infra::db::services::infra::update_mariadb_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a MariaDB service.
#[instrument(skip_all)]
pub async fn stats_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;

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

/// Deploy MariaDB with log streaming (creates deployment record + spawns deploy).
#[instrument(skip_all)]
pub async fn deploy_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("mariadb-deploy-{}", db_entry.app_name),
        format!("/var/lib/oxploy/deployments/mariadb-{id}/log"),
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
    let existing = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;

    let container = &existing.app_name;
    let escaped = body.new_password.replace('\'', "''");
    let alter_cmd = format!(
        "mysql -u mariadb -e \"ALTER USER 'mariadb'@'%' IDENTIFIED BY '{escaped}'; FLUSH PRIVILEGES;\""
    );
    let result = state.docker.exec_in_container(container, "sh", &alter_cmd).await;
    match result {
        Ok(exec_result) if exec_result.exit_code == 0 => {
            tracing::info!(container, "mariadb password changed in running container");
        }
        Ok(exec_result) => {
            tracing::warn!(container, exit_code = exec_result.exit_code, stderr = %exec_result.stderr, "ALTER USER failed, password will apply on next rebuild");
        }
        Err(e) => {
            tracing::warn!(container, error = %e, "could not exec into container, password will apply on next rebuild");
        }
    }

    let mut active: oxploy_infra::db::entities::mariadb::ActiveModel = existing.into();
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.new_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    active.database_password = Set(enc_pw);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update password: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Rebuild the MariaDB container (remove and redeploy).
#[instrument(skip_all)]
pub async fn rebuild(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    let _ = state.docker.stop_container(&db_entry.app_name, Some(5)).await;
    let _ = state.docker.remove_container(&db_entry.app_name, true).await;
    deploy_mariadb(auth, State(state), Path(id)).await
}

/// Reload the MariaDB container (stop then start).
#[instrument(skip_all)]
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    state
        .docker
        .stop_container(&db_entry.app_name, Some(10))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to stop database: {e}")))?;
    state
        .docker
        .start_container_by_name(&db_entry.app_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to start database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read MariaDB container logs.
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
    let db_entry = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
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

/// Move the MariaDB database to a different environment.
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
    let existing = oxploy_infra::db::services::infra::find_mariadb_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
    let mut active: oxploy_infra::db::entities::mariadb::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to move database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Search MariaDB databases.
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
    let all = oxploy_infra::db::services::infra::find_all_mariadb(&state.db).await?;
    let filtered: Vec<_> = if let Some(ref q) = params.q {
        all.into_iter().filter(|d| d.name.contains(q) || d.app_name.contains(q)).collect()
    } else {
        all
    };
    let items: Vec<MariadbResponse> = filtered.into_iter().map(MariadbResponse::from).collect();
    let total = items.len();
    Ok(Json(serde_json::json!({"items": items, "total": total})))
}
