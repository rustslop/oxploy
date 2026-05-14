//! Docker operations endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::{Path, Query, State}, Json};
use oxploy_domain::permissions::{Action, ResourceType};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

/// List all Docker containers (including stopped).
pub async fn list_containers(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(_state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let containers = client.list_containers().await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let items: Vec<serde_json::Value> = containers.into_iter().filter_map(|c| serde_json::to_value(c).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Inspect a Docker container by ID.
pub async fn inspect_container(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let container = client.inspect_container(&id).await
        .map_err(|e| ApiError::Upstream(format!("Failed to inspect container {id}: {e}")))?;

    let json = serde_json::to_value(&container)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize container: {e}")))?;

    Ok(Json(json))
}

/// Start a stopped container.
pub async fn start_container(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    client.start_container_by_name(&id).await
        .map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container started");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Stop a running container.
pub async fn stop_container(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    client.stop_container(&id, Some(30)).await
        .map_err(|e| ApiError::Upstream(format!("Failed to stop container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container stopped");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restart a container.
pub async fn restart_container(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    client.stop_container(&id, Some(10)).await
        .map_err(|e| ApiError::Upstream(format!("Failed to stop container {id}: {e}")))?;
    client.start_container_by_name(&id).await
        .map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container restarted");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// List all Docker images.
pub async fn list_images(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(_state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let images = client.list_images().await
        .map_err(|e| ApiError::Internal(format!("Failed to list images: {e}")))?;

    let items: Vec<serde_json::Value> = images.into_iter().filter_map(|i| serde_json::to_value(i).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker networks.
pub async fn list_networks(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(_state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let networks = client.list_networks().await
        .map_err(|e| ApiError::Internal(format!("Failed to list networks: {e}")))?;

    let items: Vec<serde_json::Value> = networks.into_iter().filter_map(|n| serde_json::to_value(n).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker volumes.
pub async fn list_volumes(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(_state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let volume_list = client.list_volumes().await
        .map_err(|e| ApiError::Internal(format!("Failed to list volumes: {e}")))?;

    let volumes = volume_list.volumes.unwrap_or_default();
    let items: Vec<serde_json::Value> = volumes.into_iter().filter_map(|v| serde_json::to_value(v).ok()).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}
