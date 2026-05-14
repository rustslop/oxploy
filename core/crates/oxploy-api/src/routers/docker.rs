//! Docker operations endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

/// List all Docker containers (including stopped).
#[instrument(skip_all)]
pub async fn list_containers(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let items: Vec<serde_json::Value> =
        containers.into_iter().filter_map(|c| serde_json::to_value(c).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Inspect a Docker container by ID.
#[instrument(skip_all)]
pub async fn inspect_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let container = state
        .docker
        .inspect_container(&id)
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to inspect container {id}: {e}")))?;

    let json = serde_json::to_value(&container)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize container: {e}")))?;

    Ok(Json(json))
}

/// Start a stopped container.
#[instrument(skip_all)]
pub async fn start_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    state
        .docker
        .start_container_by_name(&id)
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container started");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Stop a running container.
#[instrument(skip_all)]
pub async fn stop_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    state
        .docker
        .stop_container(&id, Some(30))
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to stop container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container stopped");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restart a container.
#[instrument(skip_all)]
pub async fn restart_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    state
        .docker
        .stop_container(&id, Some(10))
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to stop container {id}: {e}")))?;
    state
        .docker
        .start_container_by_name(&id)
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container restarted");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// List all Docker images.
#[instrument(skip_all)]
pub async fn list_images(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let images = state
        .docker
        .list_images()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list images: {e}")))?;

    let items: Vec<serde_json::Value> =
        images.into_iter().filter_map(|i| serde_json::to_value(i).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker networks.
#[instrument(skip_all)]
pub async fn list_networks(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let networks = state
        .docker
        .list_networks()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list networks: {e}")))?;

    let items: Vec<serde_json::Value> =
        networks.into_iter().filter_map(|n| serde_json::to_value(n).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker volumes.
#[instrument(skip_all)]
pub async fn list_volumes(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let volume_list = state
        .docker
        .list_volumes()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list volumes: {e}")))?;

    let volumes = volume_list.volumes.unwrap_or_default();
    let items: Vec<serde_json::Value> =
        volumes.into_iter().filter_map(|v| serde_json::to_value(v).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Kill a container (immediate SIGKILL).
#[instrument(skip_all)]
pub async fn kill_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    state
        .docker
        .stop_container(&id, Some(0))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to kill container: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Remove a container.
#[instrument(skip_all)]
pub async fn remove_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveContainerParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    state
        .docker
        .remove_container(&id, params.force)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to remove container: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Query parameters for container removal.
#[derive(Debug, serde::Deserialize)]
pub struct RemoveContainerParams {
    #[serde(default)]
    pub force: bool,
}

/// Get full container configuration (inspect).
#[instrument(skip_all)]
pub async fn get_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let inspect = state
        .docker
        .inspect_container(&id)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to inspect container: {e}")))?;
    Ok(Json(serde_json::to_value(&inspect).unwrap_or_default()))
}

/// Upload a file to a container (stub — requires bollard archive API).
#[instrument(skip_all)]
pub async fn upload_file_to_container(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    Ok(Json(serde_json::json!({
        "ok": false,
        "message": "File upload requires bollard put_archive API — not yet implemented"
    })))
}
