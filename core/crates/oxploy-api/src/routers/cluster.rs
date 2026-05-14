//! Docker Swarm cluster management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{Json, extract::State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::Serialize;
use tracing::instrument;

/// Cluster status response.
#[derive(Debug, Serialize)]
pub struct ClusterStatusResponse {
    /// Whether this node is in Swarm mode.
    pub swarm_active: bool,
    /// Node ID (present when in Swarm mode).
    pub node_id: Option<String>,
    /// Node role (manager/worker) when in Swarm mode.
    pub node_role: Option<String>,
    /// Number of managers in the Swarm.
    pub managers: i64,
    /// Number of workers in the Swarm.
    pub workers: i64,
}

/// Get cluster status.
#[instrument(skip_all)]
pub async fn cluster_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ClusterStatusResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let info = state.docker.inspect_system().await?;

    let Some(ref swarm) = info.swarm else {
        return Ok(Json(ClusterStatusResponse {
            swarm_active: false,
            node_id: None,
            node_role: None,
            managers: 0,
            workers: 0,
        }));
    };

    use bollard::models::LocalNodeState;
    let swarm_active = swarm.local_node_state == Some(LocalNodeState::ACTIVE);
    let node_id = swarm.node_id.clone();
    let node_role = swarm
        .control_available
        .map(|active| if active { "manager".to_string() } else { "worker".to_string() });

    let managers = swarm.managers.unwrap_or(0);
    let workers = swarm.nodes.unwrap_or(0) - managers;

    Ok(Json(ClusterStatusResponse { swarm_active, node_id, node_role, managers, workers }))
}

/// Request body for joining a cluster.
#[derive(Debug, serde::Deserialize, Validate)]
pub struct JoinClusterRequest {
    #[garde(length(min = 1, max = 255))]
    pub remote_address: String,
    #[garde(length(min = 1, max = 255))]
    pub join_token: String,
}

/// Join a Docker Swarm cluster.
#[instrument(skip_all)]
pub async fn join_cluster(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<JoinClusterRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    body.validate()?;
    state.docker.join_swarm(&body.remote_address, &body.join_token).await?;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Successfully joined Swarm at {}", body.remote_address),
    })))
}

/// Leave the Docker Swarm cluster.
#[instrument(skip_all)]
pub async fn leave_cluster(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    state.docker.leave_swarm(false).await?;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Successfully left the Swarm",
    })))
}
