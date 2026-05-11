//! Docker operations endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::{Path, State}, Json};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// List all Docker containers (including stopped).
pub async fn list_containers(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let containers = client.list_containers().await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let json = serde_json::to_value(&containers)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize containers: {e}")))?;

    Ok(Json(json))
}

/// Inspect a Docker container by ID.
pub async fn inspect_container(
    _auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let client = oxploy_infra::docker::DockerClient::connect_defaults()
        .map_err(|e| ApiError::Internal(format!("Docker connection failed: {e}")))?;

    let container = client.inspect_container(&id).await
        .map_err(|e| ApiError::Upstream(format!("Failed to inspect container {id}: {e}")))?;

    let json = serde_json::to_value(&container)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize container: {e}")))?;

    Ok(Json(json))
}
