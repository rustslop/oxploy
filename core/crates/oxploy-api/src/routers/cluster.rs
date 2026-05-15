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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- ClusterStatusResponse (Serialize) ----

    #[test]
    fn test_cluster_status_response_serialize_swarm_active() {
        let resp = ClusterStatusResponse {
            swarm_active: true,
            node_id: Some("node-abc-123".into()),
            node_role: Some("manager".into()),
            managers: 3,
            workers: 5,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["swarm_active"], true);
        assert_eq!(json["node_id"], "node-abc-123");
        assert_eq!(json["node_role"], "manager");
        assert_eq!(json["managers"], 3);
        assert_eq!(json["workers"], 5);
    }

    #[test]
    fn test_cluster_status_response_serialize_swarm_inactive() {
        let resp = ClusterStatusResponse {
            swarm_active: false,
            node_id: None,
            node_role: None,
            managers: 0,
            workers: 0,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["swarm_active"], false);
        assert_eq!(json["node_id"], serde_json::Value::Null);
        assert_eq!(json["node_role"], serde_json::Value::Null);
        assert_eq!(json["managers"], 0);
        assert_eq!(json["workers"], 0);
    }

    // ---- JoinClusterRequest (Deserialize + Validate) ----

    #[test]
    fn test_join_cluster_request_deserialize_valid() {
        let raw = r#"{"remote_address":"10.0.0.1:2377","join_token":"SWMTKN-1-abc123"}"#;
        let req: JoinClusterRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.remote_address, "10.0.0.1:2377");
        assert_eq!(req.join_token, "SWMTKN-1-abc123");
    }

    #[test]
    fn test_join_cluster_request_validate_valid() {
        let req = JoinClusterRequest {
            remote_address: "10.0.0.1:2377".into(),
            join_token: "SWMTKN-1-abcdef123456".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_join_cluster_request_validate_empty_remote_address() {
        let req = JoinClusterRequest {
            remote_address: "".into(),
            join_token: "SWMTKN-1-abc".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_empty_join_token() {
        let req = JoinClusterRequest {
            remote_address: "10.0.0.1:2377".into(),
            join_token: "".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_both_empty() {
        let req = JoinClusterRequest {
            remote_address: "".into(),
            join_token: "".into(),
        };
        assert!(req.validate().is_err());
    }
}
