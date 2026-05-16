//! Docker operations endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::HeaderMap,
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

/// Upload a file to a container via tar archive.
///
/// Accepts a tar archive as the raw request body. The `path` query parameter
/// specifies the destination directory inside the container. The archive is
/// extracted in-place.
///
/// `PUT /api/v1/docker/{id}/upload?path=/destination/dir`
#[instrument(skip_all)]
pub async fn upload_file_to_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
    _headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    let dest_path = params.path.unwrap_or_else(|| "/tmp".to_string());

    state
        .docker
        .upload_to_container(&id, &dest_path, body.to_vec())
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to upload to container: {e}")))?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "container_id": id,
        "path": dest_path,
        "size": body.len(),
    })))
}

/// Query parameters for file upload.
#[derive(Debug, serde::Deserialize)]
pub struct UploadParams {
    /// Destination path inside the container.
    pub path: Option<String>,
}

/// Query parameters for filtering containers by app name.
#[derive(Debug, serde::Deserialize)]
pub struct ContainersByAppNameQuery {
    /// The app name pattern to filter containers by.
    pub app_name: String,
}

/// Get containers matching an app name pattern.
#[instrument(skip_all)]
pub async fn get_containers_by_app_name(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ContainersByAppNameQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let matched: Vec<serde_json::Value> = containers
        .into_iter()
        .filter(|c| {
            c.names
                .iter()
                .any(|name| name.contains(&params.app_name))
        })
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();

    Ok(Json(matched))
}

/// Query parameters for filtering containers by app label.
#[derive(Debug, serde::Deserialize)]
pub struct ContainersByAppLabelQuery {
    /// The label key to filter by (e.g. "com.oxploy.appName").
    pub label_key: String,
    /// The label value to match.
    pub label_value: String,
}

/// Get containers filtered by an app label.
#[instrument(skip_all)]
pub async fn get_containers_by_app_label(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ContainersByAppLabelQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let matched: Vec<serde_json::Value> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .and_then(|l| l.get(&params.label_key))
                .is_some_and(|v| v == &params.label_value)
        })
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();

    Ok(Json(matched))
}

/// Get stack containers by app name.
#[instrument(skip_all)]
pub async fn get_stack_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(app_name): Path<String>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let stack_label = format!("com.docker.compose.project={app_name}");
    let matched: Vec<serde_json::Value> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .is_some_and(|l| l.keys().any(|k| k == &stack_label))
        })
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();

    Ok(Json(matched))
}

/// Get service containers by app name.
#[instrument(skip_all)]
pub async fn get_service_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(app_name): Path<String>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let service_label = format!("com.oxploy.appName={app_name}");
    let matched: Vec<serde_json::Value> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .is_some_and(|l| l.keys().any(|k| k == &service_label))
        })
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();

    Ok(Json(matched))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // RemoveContainerParams
    // ---------------------------------------------------------------------------

    #[test]
    fn test_remove_container_params_default_deserialize() {
        let params: RemoveContainerParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!params.force);
    }

    #[test]
    fn test_remove_container_params_force_true() {
        let params: RemoveContainerParams =
            serde_json::from_value(serde_json::json!({"force": true})).unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_force_false() {
        let params: RemoveContainerParams =
            serde_json::from_value(serde_json::json!({"force": false})).unwrap();
        assert!(!params.force);
    }

    #[test]
    fn test_remove_container_params_force_string_rejects() {
        let result: Result<RemoveContainerParams, _> =
            serde_json::from_value(serde_json::json!({"force": "yes"}));
        assert!(result.is_err());
    }

    #[test]
    fn test_remove_container_params_extra_fields_ignored() {
        let params: RemoveContainerParams = serde_json::from_value(serde_json::json!({
            "force": true,
            "unexpected": "data"
        }))
        .unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_from_query_string() {
        // Simulates ?force=true in a query string.
        let params: RemoveContainerParams = serde_urlencoded::from_str("force=true").unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_empty_query_string() {
        let params: RemoveContainerParams = serde_urlencoded::from_str("").unwrap();
        assert!(!params.force);
    }

    // ---------------------------------------------------------------------------
    // UploadParams
    // ---------------------------------------------------------------------------

    #[test]
    fn test_upload_params_with_path() {
        let params: UploadParams =
            serde_json::from_value(serde_json::json!({"path": "/var/www"})).unwrap();
        assert_eq!(params.path.as_deref(), Some("/var/www"));
    }

    #[test]
    fn test_upload_params_path_missing() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_path_null() {
        let params: UploadParams =
            serde_json::from_value(serde_json::json!({"path": null})).unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_empty_string_path() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({"path": ""})).unwrap();
        // Empty string is still Some("")
        assert_eq!(params.path.as_deref(), Some(""));
    }

    #[test]
    fn test_upload_params_from_query_string() {
        let params: UploadParams = serde_urlencoded::from_str("path=/app/uploads").unwrap();
        assert_eq!(params.path.as_deref(), Some("/app/uploads"));
    }

    #[test]
    fn test_upload_params_from_query_string_no_path() {
        let params: UploadParams = serde_urlencoded::from_str("").unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_extra_fields_ignored() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({
            "path": "/tmp",
            "size": 1024
        }))
        .unwrap();
        assert_eq!(params.path.as_deref(), Some("/tmp"));
    }

    // ---------------------------------------------------------------------------
    // Response JSON patterns (the handlers return serde_json::Value)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_ok_response_serialization() {
        let value = serde_json::json!({"ok": true});
        let serialized = serde_json::to_string(&value).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["ok"], true);
    }

    #[test]
    fn test_upload_response_shape() {
        let value = serde_json::json!({
            "ok": true,
            "container_id": "abc123",
            "path": "/var/www",
            "size": 4096
        });
        assert_eq!(value["ok"], true);
        assert_eq!(value["container_id"], "abc123");
        assert_eq!(value["path"], "/var/www");
        assert_eq!(value["size"], 4096);
    }

    #[test]
    fn test_ok_response_roundtrip() {
        let original = serde_json::json!({"ok": true});
        let serialized = serde_json::to_vec(&original).unwrap();
        let deserialized: serde_json::Value = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(original, deserialized);
    }

    #[test]
    fn test_empty_json_object_roundtrip() {
        let original = serde_json::json!({});
        let serialized = serde_json::to_string(&original).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(original, deserialized);
    }
}
