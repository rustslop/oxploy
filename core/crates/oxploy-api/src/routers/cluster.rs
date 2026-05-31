//! Docker Swarm cluster management endpoints.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts`

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{Json, extract::{Path, State}};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Cluster status
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Join tokens
// ---------------------------------------------------------------------------

/// Swarm join token response.
#[derive(Debug, Serialize)]
pub struct JoinTokenResponse {
    /// The `docker swarm join` command to run on the target node.
    pub command: String,
    /// Docker Engine version on this manager.
    pub docker_version: String,
}

/// Get the worker join token for this Swarm.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `addWorker`
#[instrument(skip_all)]
pub async fn get_worker_join_token(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<JoinTokenResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let swarm = state.docker.inspect_swarm().await?;
    let version = state.docker.docker_version().await?;

    let join_tokens = swarm
        .join_tokens
        .ok_or_else(|| ApiError::Internal("Swarm has no join tokens".into()))?;

    let worker_token = join_tokens
        .worker
        .ok_or_else(|| ApiError::Internal("Swarm has no worker join token".into()))?;

    let info = state.docker.inspect_system().await?;
    let addr = info
        .swarm
        .as_ref()
        .and_then(|s| s.node_addr.clone())
        .unwrap_or_else(|| "127.0.0.1".to_string());

    Ok(Json(JoinTokenResponse {
        command: format!("docker swarm join --token {worker_token} {addr}:2377"),
        docker_version: version.version.unwrap_or_else(|| "unknown".to_string()),
    }))
}

/// Get the manager join token for this Swarm.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `addManager`
#[instrument(skip_all)]
pub async fn get_manager_join_token(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<JoinTokenResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let swarm = state.docker.inspect_swarm().await?;
    let version = state.docker.docker_version().await?;

    let join_tokens = swarm
        .join_tokens
        .ok_or_else(|| ApiError::Internal("Swarm has no join tokens".into()))?;

    let manager_token = join_tokens
        .manager
        .ok_or_else(|| ApiError::Internal("Swarm has no manager join token".into()))?;

    let info = state.docker.inspect_system().await?;
    let addr = info
        .swarm
        .as_ref()
        .and_then(|s| s.node_addr.clone())
        .unwrap_or_else(|| "127.0.0.1".to_string());

    Ok(Json(JoinTokenResponse {
        command: format!("docker swarm join --token {manager_token} {addr}:2377"),
        docker_version: version.version.unwrap_or_else(|| "unknown".to_string()),
    }))
}

// ---------------------------------------------------------------------------
// Join / Leave cluster
// ---------------------------------------------------------------------------

/// Request body for joining a cluster.
#[derive(Debug, Deserialize, Validate)]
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

// ---------------------------------------------------------------------------
// Node listing
// ---------------------------------------------------------------------------

/// Swarm node summary for the cluster listing.
#[derive(Debug, Serialize)]
pub struct ClusterNodeSummary {
    /// Node ID.
    pub id: String,
    /// Node hostname.
    pub hostname: Option<String>,
    /// Node status state (ready, down, etc.).
    pub status: Option<String>,
    /// Node role (manager or worker).
    pub role: Option<String>,
    /// Node availability (active, pause, drain).
    pub availability: Option<String>,
    /// Engine version.
    pub engine_version: Option<String>,
    /// Platform OS.
    pub os: Option<String>,
    /// Platform architecture.
    pub arch: Option<String>,
    /// Whether this is the swarm leader.
    pub leader: Option<bool>,
    /// Manager address (for manager nodes).
    pub manager_addr: Option<String>,
}

/// List all Swarm nodes.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `getNodes`
#[instrument(skip_all)]
pub async fn list_nodes(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ClusterNodeSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let nodes = state.docker.list_nodes().await?;

    let summaries: Vec<ClusterNodeSummary> = nodes
        .into_iter()
        .map(|node| {
            let description = node.description.as_ref();
            let hostname = description.and_then(|d| d.hostname.clone());
            let engine_version =
                description.and_then(|d| d.engine.as_ref()).and_then(|e| e.engine_version.clone());
            let os = description.and_then(|d| d.platform.as_ref()).and_then(|p| p.os.clone());
            let arch =
                description.and_then(|d| d.platform.as_ref()).and_then(|p| p.architecture.clone());

            let status = node
                .status
                .as_ref()
                .and_then(|s| s.state)
                .map(|s| format!("{s:?}").to_lowercase());
            let role =
                node.spec.as_ref().and_then(|s| s.role).map(|r| format!("{r:?}").to_lowercase());
            let availability = node
                .spec
                .as_ref()
                .and_then(|s| s.availability)
                .map(|a| format!("{a:?}").to_lowercase());

            let leader = node.manager_status.as_ref().and_then(|m| m.leader);
            let manager_addr = node.manager_status.as_ref().and_then(|m| m.addr.clone());

            ClusterNodeSummary {
                id: node.id.unwrap_or_default(),
                hostname,
                status,
                role,
                availability,
                engine_version,
                os,
                arch,
                leader,
                manager_addr,
            }
        })
        .collect();

    Ok(Json(summaries))
}

// ---------------------------------------------------------------------------
// Node management
// ---------------------------------------------------------------------------

/// Request body for removing a worker node.
#[derive(Debug, Deserialize)]
pub struct RemoveNodeRequest {
    /// If true, drain the node before removing it (graceful removal).
    /// Defaults to `true` for safety.
    #[serde(default = "default_true")]
    pub drain: bool,
    /// If true, force remove even if the node is still running tasks.
    #[serde(default)]
    pub force: bool,
}

const fn default_true() -> bool {
    true
}

/// Drain a Swarm node.
///
/// Maps to: `docker node update --availability drain <nodeId>`
#[instrument(skip_all)]
pub async fn drain_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.drain_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "drained Swarm node via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} drained successfully"),
    })))
}

/// Activate a Swarm node.
#[instrument(skip_all)]
pub async fn activate_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.activate_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "activated Swarm node via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} activated successfully"),
    })))
}

/// Pause a Swarm node.
#[instrument(skip_all)]
pub async fn pause_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.pause_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "paused Swarm node via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} paused successfully"),
    })))
}

/// Remove a Swarm node from the cluster.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `removeWorker`
#[instrument(skip_all)]
pub async fn remove_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
    Json(body): Json<RemoveNodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    validate_node_id(&node_id)?;

    if body.drain {
        state.docker.drain_and_remove_node(&node_id).await?;
        tracing::info!(node_id = %node_id, "drained and removed Swarm node via API");
    } else {
        state.docker.remove_node(&node_id, body.force).await?;
        tracing::info!(node_id = %node_id, force = body.force, "removed Swarm node via API");
    }

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} removed from cluster"),
    })))
}

/// Force-remove a Swarm node (drains first).
#[instrument(skip_all)]
pub async fn force_remove_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.drain_and_remove_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "force-removed Swarm node via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} force-removed from cluster"),
    })))
}

/// Promote a Swarm worker node to manager.
///
/// Maps to: `docker node promote <nodeId>`
#[instrument(skip_all)]
pub async fn promote_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.promote_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "promoted Swarm node to manager via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} promoted to manager"),
    })))
}

/// Demote a Swarm manager node to worker.
///
/// Maps to: `docker node demote <nodeId>`
#[instrument(skip_all)]
pub async fn demote_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    state.docker.demote_node(&node_id).await?;

    tracing::info!(node_id = %node_id, "demoted Swarm node to worker via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Node {node_id} demoted to worker"),
    })))
}

// ---------------------------------------------------------------------------
// Node label management
// ---------------------------------------------------------------------------

/// Response for listing node labels.
#[derive(Debug, Serialize)]
pub struct NodeLabelsResponse {
    /// Node ID.
    pub node_id: String,
    /// Current labels on the node.
    pub labels: Vec<(String, String)>,
}

/// Get all labels on a Swarm node.
///
/// Returns the current label set from the node spec. Labels are used for
/// placement constraints (e.g., `node.labels.gpu == true`).
///
/// Maps to: `docker node inspect <nodeId>` (`.Spec.Labels`)
#[instrument(skip_all)]
pub async fn get_node_labels(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<NodeLabelsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    validate_node_id(&node_id)?;

    let labels = state.docker.get_node_labels(&node_id).await?;
    let label_pairs: Vec<(String, String)> = labels.into_iter().collect();

    Ok(Json(NodeLabelsResponse { node_id, labels: label_pairs }))
}

/// Request body for setting all labels on a node.
#[derive(Debug, Deserialize, Validate)]
pub struct SetNodeLabelsRequest {
    /// The complete set of labels to apply. Replaces all existing labels.
    #[garde(length(min = 0, max = 50))]
    pub labels: std::collections::HashMap<String, String>,
}

/// Replace all labels on a Swarm node.
///
/// This is a full replacement: any labels not included in the request body
/// will be removed. To add labels without removing existing ones, use the
/// `POST /cluster/nodes/{nodeId}/labels/{key}` endpoint instead.
///
/// Maps to: editing `.Spec.Labels` in `docker node update`
#[instrument(skip_all)]
pub async fn set_node_labels(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(node_id): Path<String>,
    Json(body): Json<SetNodeLabelsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    body.validate()?;

    // Validate each label key/value
    for (key, value) in &body.labels {
        validate_label_key(key)?;
        validate_label_value(value)?;
    }

    let count = body.labels.len();
    state.docker.set_node_labels(&node_id, body.labels).await?;

    tracing::info!(node_id = %node_id, count, "set node labels via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Set {count} labels on node {node_id}"),
    })))
}

/// Request body for adding/updating a single label.
#[derive(Debug, Deserialize, Validate)]
pub struct AddNodeLabelRequest {
    /// The label value.
    #[garde(length(min = 1, max = 255))]
    pub value: String,
}

/// Add or update a single label on a Swarm node.
///
/// This is the equivalent of `docker node update --label-add <key>=<value> <nodeId>`.
/// Existing labels are preserved; only the specified key is added or updated.
///
/// Maps to: `dokploy/packages/server/src/utils/gpu-setup.ts` -> `addGpuLabel`
/// (which uses `docker node update --label-add gpu=true <nodeId>`)
#[instrument(skip_all)]
pub async fn add_node_label(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((node_id, key)): Path<(String, String)>,
    Json(body): Json<AddNodeLabelRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    validate_label_key(&key)?;
    body.validate()?;

    state.docker.add_node_label(&node_id, &key, &body.value).await?;

    tracing::info!(node_id = %node_id, key = %key, "added node label via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Label '{key}' set on node {node_id}"),
    })))
}

/// Remove a single label from a Swarm node.
///
/// This is the equivalent of `docker node update --label-rm <key> <nodeId>`.
/// If the label does not exist, this is a no-op.
#[instrument(skip_all)]
pub async fn remove_node_label(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((node_id, key)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    validate_node_id(&node_id)?;
    validate_label_key(&key)?;

    state.docker.remove_node_label(&node_id, &key).await?;

    tracing::info!(node_id = %node_id, key = %key, "removed node label via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Label '{key}' removed from node {node_id}"),
    })))
}

/// Validate a label key to prevent injection attacks.
///
/// Label keys must follow Docker's conventions: alphanumeric, dots, hyphens,
/// underscores. No shell metacharacters or null bytes.
fn validate_label_key(key: &str) -> Result<(), ApiError> {
    if key.is_empty() {
        return Err(ApiError::BadRequest("label key cannot be empty".to_string()));
    }
    if key.len() > 255 {
        return Err(ApiError::BadRequest("label key too long (max 255 chars)".to_string()));
    }
    // Docker label keys: lowercase alphanumeric, dots, hyphens, underscores,
    // with optional namespace prefix (e.g., "com.example.my-label")
    if key.contains(|c: char| {
        !c.is_alphanumeric()
            && c != '.'
            && c != '-'
            && c != '_'
            && c != '/'
    }) {
        return Err(ApiError::BadRequest(
            "label key contains invalid characters (only alphanumeric, dot, hyphen, underscore, slash allowed)"
                .to_string(),
        ));
    }
    Ok(())
}

/// Validate a label value.
fn validate_label_value(value: &str) -> Result<(), ApiError> {
    if value.len() > 255 {
        return Err(ApiError::BadRequest("label value too long (max 255 chars)".to_string()));
    }
    // Reject null bytes
    if value.contains('\0') {
        return Err(ApiError::BadRequest("label value contains null byte".to_string()));
    }
    Ok(())
}

/// Validate a Swarm node ID to prevent injection attacks.
fn validate_node_id(node_id: &str) -> Result<(), ApiError> {
    if node_id.is_empty() {
        return Err(ApiError::BadRequest("node ID cannot be empty".to_string()));
    }
    if node_id.len() > 255 {
        return Err(ApiError::BadRequest("node ID too long".to_string()));
    }
    if node_id.contains(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '.') {
        return Err(ApiError::BadRequest(
            "node ID contains invalid characters (only alphanumeric, underscore, hyphen, dot allowed)"
                .to_string(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- ClusterStatusResponse ----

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

    // ---- JoinTokenResponse ----

    #[test]
    fn test_join_token_response_serialize() {
        let resp = JoinTokenResponse {
            command: "docker swarm join --token SWMTKN-1-abc 10.0.0.1:2377".into(),
            docker_version: "24.0.7".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(
            json["command"],
            "docker swarm join --token SWMTKN-1-abc 10.0.0.1:2377"
        );
        assert_eq!(json["docker_version"], "24.0.7");
    }

    // ---- JoinClusterRequest ----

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
        let req =
            JoinClusterRequest { remote_address: "".into(), join_token: "SWMTKN-1-abc".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_empty_join_token() {
        let req =
            JoinClusterRequest { remote_address: "10.0.0.1:2377".into(), join_token: "".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_both_empty() {
        let req = JoinClusterRequest { remote_address: "".into(), join_token: "".into() };
        assert!(req.validate().is_err());
    }

    // ---- ClusterNodeSummary ----

    #[test]
    fn test_cluster_node_summary_full() {
        let n = ClusterNodeSummary {
            id: "node-abc".into(),
            hostname: Some("worker-01".into()),
            status: Some("ready".into()),
            role: Some("worker".into()),
            availability: Some("active".into()),
            engine_version: Some("24.0.7".into()),
            os: Some("linux".into()),
            arch: Some("x86_64".into()),
            leader: Some(false),
            manager_addr: None,
        };
        let json = serde_json::to_value(&n).expect("serialize");
        assert_eq!(json["id"], "node-abc");
        assert_eq!(json["hostname"], "worker-01");
        assert_eq!(json["status"], "ready");
        assert_eq!(json["role"], "worker");
        assert_eq!(json["availability"], "active");
        assert_eq!(json["engine_version"], "24.0.7");
        assert_eq!(json["leader"], false);
    }

    #[test]
    fn test_cluster_node_summary_manager_leader() {
        let n = ClusterNodeSummary {
            id: "node-mgr".into(),
            hostname: Some("manager-01".into()),
            status: Some("ready".into()),
            role: Some("manager".into()),
            availability: Some("active".into()),
            engine_version: Some("24.0.7".into()),
            os: Some("linux".into()),
            arch: Some("aarch64".into()),
            leader: Some(true),
            manager_addr: Some("10.0.0.1:2377".into()),
        };
        let json = serde_json::to_value(&n).expect("serialize");
        assert_eq!(json["role"], "manager");
        assert_eq!(json["leader"], true);
        assert_eq!(json["manager_addr"], "10.0.0.1:2377");
    }

    #[test]
    fn test_cluster_node_summary_minimal() {
        let n = ClusterNodeSummary {
            id: "node-empty".into(),
            hostname: None,
            status: None,
            role: None,
            availability: None,
            engine_version: None,
            os: None,
            arch: None,
            leader: None,
            manager_addr: None,
        };
        let json = serde_json::to_value(&n).expect("serialize");
        assert_eq!(json["hostname"], serde_json::Value::Null);
        assert_eq!(json["status"], serde_json::Value::Null);
        assert_eq!(json["role"], serde_json::Value::Null);
    }

    // ---- RemoveNodeRequest ----

    #[test]
    fn test_remove_node_request_defaults() {
        let raw = r#"{}"#;
        let req: RemoveNodeRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.drain, "drain should default to true");
        assert!(!req.force, "force should default to false");
    }

    #[test]
    fn test_remove_node_request_drain_false_force_true() {
        let raw = r#"{"drain": false, "force": true}"#;
        let req: RemoveNodeRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(!req.drain);
        assert!(req.force);
    }

    // ---- validate_node_id ----

    #[test]
    fn test_validate_node_id_valid_alphanumeric() {
        assert!(validate_node_id("abc123").is_ok());
    }

    #[test]
    fn test_validate_node_id_valid_with_hyphens() {
        assert!(validate_node_id("my-worker-node-01").is_ok());
    }

    #[test]
    fn test_validate_node_id_valid_with_dots() {
        assert!(validate_node_id("worker-01.example.com").is_ok());
    }

    #[test]
    fn test_validate_node_id_rejects_empty() {
        match validate_node_id("") {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("empty"), "expected 'empty' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_node_id_rejects_too_long() {
        let long_id = "a".repeat(256);
        match validate_node_id(&long_id) {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("too long"), "expected 'too long' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_node_id_rejects_shell_injection() {
        assert!(validate_node_id("node; rm -rf /").is_err());
    }

    #[test]
    fn test_validate_node_id_rejects_path_traversal() {
        assert!(validate_node_id("../../etc/passwd").is_err());
    }

    #[test]
    fn test_validate_node_id_rejects_spaces() {
        assert!(validate_node_id("node with spaces").is_err());
    }

    #[test]
    fn test_validate_node_id_rejects_special_chars() {
        assert!(validate_node_id("node@host").is_err());
        assert!(validate_node_id("node$var").is_err());
    }

    #[test]
    fn test_validate_node_id_accepts_real_docker_node_id() {
        assert!(validate_node_id("abcdefghij1234567890abcde").is_ok());
    }

    #[test]
    fn test_default_true_is_true() {
        assert!(default_true());
    }

    // ---- NodeLabelsResponse ----

    #[test]
    fn test_node_labels_response_serialize() {
        let resp = NodeLabelsResponse {
            node_id: "node-abc".into(),
            labels: vec![
                ("gpu".into(), "true".into()),
                ("zone".into(), "us-east-1".into()),
            ],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["node_id"], "node-abc");
        assert_eq!(json["labels"].as_array().map(|a| a.len()), Some(2));
    }

    #[test]
    fn test_node_labels_response_empty() {
        let resp = NodeLabelsResponse {
            node_id: "node-empty".into(),
            labels: vec![],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["labels"].as_array().map(|a| a.len()), Some(0));
    }

    // ---- SetNodeLabelsRequest ----

    #[test]
    fn test_set_node_labels_request_deserialize() {
        let raw = r#"{"labels":{"gpu":"true","zone":"us-east"}}"#;
        let req: SetNodeLabelsRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.labels.len(), 2);
        assert_eq!(req.labels["gpu"], "true");
        assert_eq!(req.labels["zone"], "us-east");
    }

    #[test]
    fn test_set_node_labels_request_deserialize_empty() {
        let raw = r#"{"labels":{}}"#;
        let req: SetNodeLabelsRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.labels.is_empty());
    }

    #[test]
    fn test_set_node_labels_request_validate_valid() {
        let req = SetNodeLabelsRequest {
            labels: {
                let mut m = std::collections::HashMap::new();
                m.insert("gpu".into(), "true".into());
                m.insert("zone".into(), "us-east-1".into());
                m
            },
        };
        assert!(req.validate().is_ok());
    }

    // ---- AddNodeLabelRequest ----

    #[test]
    fn test_add_node_label_request_deserialize() {
        let raw = r#"{"value":"true"}"#;
        let req: AddNodeLabelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.value, "true");
    }

    #[test]
    fn test_add_node_label_request_validate_valid() {
        let req = AddNodeLabelRequest { value: "us-east-1".into() };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_add_node_label_request_validate_empty_value() {
        let req = AddNodeLabelRequest { value: "".into() };
        assert!(req.validate().is_err());
    }

    // ---- validate_label_key ----

    #[test]
    fn test_validate_label_key_valid() {
        assert!(validate_label_key("gpu").is_ok());
        assert!(validate_label_key("com.example.my-label").is_ok());
        assert!(validate_label_key("zone").is_ok());
        assert!(validate_label_key("node.region/datacenter").is_ok());
    }

    #[test]
    fn test_validate_label_key_rejects_empty() {
        match validate_label_key("") {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("empty"), "expected 'empty' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_label_key_rejects_too_long() {
        let long_key = "a".repeat(256);
        match validate_label_key(&long_key) {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("too long"), "expected 'too long' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_label_key_rejects_spaces() {
        assert!(validate_label_key("my label").is_err());
    }

    #[test]
    fn test_validate_label_key_rejects_shell_chars() {
        assert!(validate_label_key("key;rm -rf /").is_err());
        assert!(validate_label_key("key$(cmd)").is_err());
        assert!(validate_label_key("key`cmd`").is_err());
    }

    // ---- validate_label_value ----

    #[test]
    fn test_validate_label_value_valid() {
        assert!(validate_label_value("true").is_ok());
        assert!(validate_label_value("us-east-1").is_ok());
        assert!(validate_label_value("").is_ok());
    }

    #[test]
    fn test_validate_label_value_rejects_null() {
        assert!(validate_label_value("hello\0world").is_err());
    }

    #[test]
    fn test_validate_label_value_rejects_too_long() {
        let long_val = "a".repeat(256);
        assert!(validate_label_value(&long_val).is_err());
    }
}
