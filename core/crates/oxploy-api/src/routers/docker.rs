//! Docker operations endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::{Path, Query, State}, Json};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

/// List all Docker containers (including stopped).
pub async fn list_containers(
    _auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(_state): State<AppState>,
) -> Result<Json<PaginatedResponse<serde_json::Value>>, ApiError> {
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
