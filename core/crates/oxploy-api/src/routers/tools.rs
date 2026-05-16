//! Tool deployment endpoints (Drone CI, Redis Commander, Adminer, Museum).
//!
//! Maps to: dokploy/ apps that integrate external tools as Docker containers.

#![allow(missing_docs, clippy::missing_errors_doc)]

use std::collections::HashMap;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{Json, extract::State};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Container label prefix for all Oxploy-managed tools.
const TOOL_LABEL_KEY: &str = "com.oxploy.tool";

/// The network all tool containers join.
const TOOL_NETWORK: &str = "dokploy-network";

/// Response returned by the status endpoint.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    /// Whether the tool container is currently running.
    pub running: bool,
    /// Container ID (present when running).
    pub container_id: Option<String>,
}

// ---------------------------------------------------------------------------
// Drone CI
// ---------------------------------------------------------------------------

/// Deploy Drone CI container.
#[instrument(skip_all)]
pub async fn deploy_drone_ci(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    let container_name = "oxploy-drone-ci";

    // If already running, return current status.
    if let Some(status) = get_tool_status(&state.docker, "drone-ci").await? {
        return Ok(Json(status));
    }

    let mut labels = HashMap::new();
    labels.insert(TOOL_LABEL_KEY.to_string(), "drone-ci".to_string());

    let binds = vec![
        "/var/run/docker.sock:/var/run/docker.sock".to_string(),
        "/etc/dokploy/drone:/data".to_string(),
    ];

    state
        .docker
        .create_and_start_full(
            container_name,
            "drone/drone:2",
            HashMap::new(),
            labels,
            binds,
            vec![(8080u16, 80u16, "tcp")],
            Some(TOOL_NETWORK),
            Some("unless-stopped"),
            vec![],
        )
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to deploy Drone CI: {e}")))?;

    tracing::info!("Drone CI deployed");
    Ok(Json(ToolStatus {
        running: true,
        container_id: None,
    }))
}

/// Stop and remove the Drone CI container.
#[instrument(skip_all)]
pub async fn stop_drone_ci(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    stop_tool(&state.docker, "drone-ci").await?;
    Ok(Json(ToolStatus {
        running: false,
        container_id: None,
    }))
}

/// Check Drone CI status.
#[instrument(skip_all)]
pub async fn status_drone_ci(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let status = get_tool_status(&state.docker, "drone-ci")
        .await?
        .unwrap_or(ToolStatus {
            running: false,
            container_id: None,
        });
    Ok(Json(status))
}

// ---------------------------------------------------------------------------
// Redis Commander
// ---------------------------------------------------------------------------

/// Deploy Redis Commander container.
#[instrument(skip_all)]
pub async fn deploy_redis_commander(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    let container_name = "oxploy-redis-commander";

    if let Some(status) = get_tool_status(&state.docker, "redis-commander").await? {
        return Ok(Json(status));
    }

    let mut labels = HashMap::new();
    labels.insert(TOOL_LABEL_KEY.to_string(), "redis-commander".to_string());

    state
        .docker
        .create_and_start_full(
            container_name,
            "rediscommander/redis-commander:latest",
            HashMap::new(),
            labels,
            vec![],
            vec![(8081u16, 8081u16, "tcp")],
            Some(TOOL_NETWORK),
            Some("unless-stopped"),
            vec![],
        )
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to deploy Redis Commander: {e}")))?;

    tracing::info!("Redis Commander deployed");
    Ok(Json(ToolStatus {
        running: true,
        container_id: None,
    }))
}

/// Stop and remove the Redis Commander container.
#[instrument(skip_all)]
pub async fn stop_redis_commander(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    stop_tool(&state.docker, "redis-commander").await?;
    Ok(Json(ToolStatus {
        running: false,
        container_id: None,
    }))
}

/// Check Redis Commander status.
#[instrument(skip_all)]
pub async fn status_redis_commander(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let status = get_tool_status(&state.docker, "redis-commander")
        .await?
        .unwrap_or(ToolStatus {
            running: false,
            container_id: None,
        });
    Ok(Json(status))
}

// ---------------------------------------------------------------------------
// Adminer
// ---------------------------------------------------------------------------

/// Deploy Adminer container.
#[instrument(skip_all)]
pub async fn deploy_adminer(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    let container_name = "oxploy-adminer";

    if let Some(status) = get_tool_status(&state.docker, "adminer").await? {
        return Ok(Json(status));
    }

    let mut labels = HashMap::new();
    labels.insert(TOOL_LABEL_KEY.to_string(), "adminer".to_string());

    state
        .docker
        .create_and_start_full(
            container_name,
            "adminer:latest",
            HashMap::new(),
            labels,
            vec![],
            vec![(8082u16, 8080u16, "tcp")],
            Some(TOOL_NETWORK),
            Some("unless-stopped"),
            vec![],
        )
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to deploy Adminer: {e}")))?;

    tracing::info!("Adminer deployed");
    Ok(Json(ToolStatus {
        running: true,
        container_id: None,
    }))
}

/// Stop and remove the Adminer container.
#[instrument(skip_all)]
pub async fn stop_adminer(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    stop_tool(&state.docker, "adminer").await?;
    Ok(Json(ToolStatus {
        running: false,
        container_id: None,
    }))
}

/// Check Adminer status.
#[instrument(skip_all)]
pub async fn status_adminer(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let status = get_tool_status(&state.docker, "adminer")
        .await?
        .unwrap_or(ToolStatus {
            running: false,
            container_id: None,
        });
    Ok(Json(status))
}

// ---------------------------------------------------------------------------
// Museum (Registry UI)
// ---------------------------------------------------------------------------

/// Deploy Museum (Docker registry UI) container.
#[instrument(skip_all)]
pub async fn deploy_museum(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;

    let container_name = "oxploy-museum";

    if let Some(status) = get_tool_status(&state.docker, "museum").await? {
        return Ok(Json(status));
    }

    let mut labels = HashMap::new();
    labels.insert(TOOL_LABEL_KEY.to_string(), "museum".to_string());

    let binds =
        vec!["/etc/dokploy/museum:/data".to_string()];

    state
        .docker
        .create_and_start_full(
            container_name,
            "registry:2",
            HashMap::new(),
            labels,
            binds,
            vec![(8083u16, 5000u16, "tcp")],
            Some(TOOL_NETWORK),
            Some("unless-stopped"),
            vec![],
        )
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to deploy Museum: {e}")))?;

    tracing::info!("Museum deployed");
    Ok(Json(ToolStatus {
        running: true,
        container_id: None,
    }))
}

/// Stop and remove the Museum container.
#[instrument(skip_all)]
pub async fn stop_museum(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    stop_tool(&state.docker, "museum").await?;
    Ok(Json(ToolStatus {
        running: false,
        container_id: None,
    }))
}

/// Check Museum status.
#[instrument(skip_all)]
pub async fn status_museum(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ToolStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let status = get_tool_status(&state.docker, "museum")
        .await?
        .unwrap_or(ToolStatus {
            running: false,
            container_id: None,
        });
    Ok(Json(status))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Check whether a tool container (identified by label `com.oxploy.tool=<tool_name>`)
/// is running. Returns `Some(ToolStatus)` when found, `None` otherwise.
async fn get_tool_status(
    docker: &oxploy_infra::docker::DockerClient,
    tool_name: &str,
) -> Result<Option<ToolStatus>, ApiError> {
    let container_id = docker
        .find_container_by_label(TOOL_LABEL_KEY, tool_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to query tool status: {e}")))?;

    Ok(container_id.map(|id| ToolStatus {
        running: true,
        container_id: Some(id),
    }))
}

/// Stop and remove a tool container by label.
async fn stop_tool(
    docker: &oxploy_infra::docker::DockerClient,
    tool_name: &str,
) -> Result<(), ApiError> {
    let container_id = docker
        .find_container_by_label(TOOL_LABEL_KEY, tool_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to find tool container: {e}")))?;

    if let Some(id) = container_id {
        docker
            .stop_container(&id, Some(30))
            .await
            .map_err(|e| ApiError::Upstream(format!("Failed to stop tool container: {e}")))?;
        docker
            .remove_container(&id, true)
            .await
            .map_err(|e| ApiError::Upstream(format!("Failed to remove tool container: {e}")))?;
        tracing::info!(tool = tool_name, "tool container stopped and removed");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tool_status_serialization() {
        let status = ToolStatus {
            running: true,
            container_id: Some("abc123".to_string()),
        };
        let json = serde_json::to_string(&status).unwrap();
        let parsed: ToolStatus = serde_json::from_str(&json).unwrap();
        assert!(parsed.running);
        assert_eq!(parsed.container_id.as_deref(), Some("abc123"));
    }

    #[test]
    fn test_tool_status_not_running() {
        let status = ToolStatus {
            running: false,
            container_id: None,
        };
        let json = serde_json::to_string(&status).unwrap();
        let parsed: ToolStatus = serde_json::from_str(&json).unwrap();
        assert!(!parsed.running);
        assert!(parsed.container_id.is_none());
    }

    #[test]
    fn test_tool_status_deserialization_unknown_fields() {
        let json = r#"{"running": true, "containerId": "abc", "extraField": 42}"#;
        let parsed: ToolStatus = serde_json::from_str(json).unwrap();
        assert!(parsed.running);
    }
}
