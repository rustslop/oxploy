//! Docker Swarm cluster management endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::docker::ServerQuery;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::process::ProcessExecutor;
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
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<ClusterStatusResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let info_res = ctx.docker().inspect_system().await;
    ctx.close().await;
    let info = info_res?;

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
#[serde(deny_unknown_fields)]
pub struct JoinClusterRequest {
    #[garde(length(min = 1, max = 255))]
    pub remote_address: String,
    /// Swarm port on the manager. Docker's default applies when not set.
    #[garde(skip)]
    pub remote_port: Option<u16>,
    #[garde(length(min = 1, max = 255))]
    pub join_token: String,
}

/// Join a Docker Swarm cluster.
#[instrument(skip_all)]
pub async fn join_cluster(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<JoinClusterRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    body.validate()?;
    let remote = body
        .remote_port
        .map_or_else(|| body.remote_address.clone(), |p| format!("{}:{p}", body.remote_address));
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let join_res = ctx.docker().join_swarm(&remote, &body.join_token).await;
    ctx.close().await;
    join_res?;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Successfully joined Swarm at {}", body.remote_address),
    })))
}

/// Leave the Docker Swarm cluster.
#[instrument(skip_all)]
pub async fn leave_cluster(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let leave_res = ctx.docker().leave_swarm(false).await;
    ctx.close().await;
    leave_res?;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Successfully left the Swarm",
    })))
}

// ---------------------------------------------------------------------------
// Node management (servers-monitoring task 7)
// ---------------------------------------------------------------------------

/// Request body for updating a node's availability (drain/activate/pause).
#[derive(Debug, serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateNodeRequest {
    #[garde(length(min = 1, max = 255))]
    pub node_id: String,
    /// `active` | `pause` | `drain`.
    #[garde(length(min = 1, max = 16))]
    pub availability: String,
}

/// Update a Swarm node's availability (drain or re-activate a worker).
#[instrument(skip_all)]
pub async fn update_node(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<UpdateNodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    body.validate()?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let update_res = ctx.docker().update_node_availability(&body.node_id, &body.availability).await;
    ctx.close().await;
    update_res?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "nodeId": body.node_id,
        "availability": body.availability,
    })))
}

/// Query parameters for node removal.
#[derive(Debug, serde::Deserialize)]
pub struct RemoveNodeParams {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Remove a drained worker node from the Swarm.
#[instrument(skip_all)]
pub async fn remove_node(
    auth: AuthUser,
    State(state): State<AppState>,
    axum::extract::Path(node_id): axum::extract::Path<String>,
    Query(params): Query<RemoveNodeParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let remove_res = ctx.docker().remove_node(&node_id, params.force).await;
    ctx.close().await;
    remove_res?;
    Ok(Json(serde_json::json!({"status": "ok", "nodeId": node_id})))
}

/// Get the Swarm join tokens (worker + manager).
///
/// Admin-only (defer #19): the tokens are cluster-wide credentials — any
/// holder can join an arbitrary node, so read access to servers is not a
/// sufficient bar.
#[instrument(skip_all)]
pub async fn join_tokens(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let tokens_res = ctx.docker().swarm_join_tokens().await;
    ctx.close().await;
    let (worker, manager) = tokens_res?;
    Ok(Json(serde_json::json!({"worker": worker, "manager": manager})))
}

/// Request body for adding a node from a stored remote server.
#[derive(Debug, serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct AddNodeRequest {
    /// Stored server id whose daemon joins the local Swarm.
    #[garde(length(min = 1, max = 255))]
    pub server_id: String,
    /// `worker` or `manager`.
    #[garde(length(min = 1, max = 16))]
    pub role: String,
}

/// Add a stored remote server to the local Swarm.
///
/// Remote-aware (servers-monitoring task 7): fetches the matching join
/// token from the local swarm, then executes `docker swarm join` on the
/// remote server over SSH using its configured key. Only the join address
/// and token (server-controlled values) are interpolated into the command.
#[instrument(skip_all)]
pub async fn add_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AddNodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    body.validate()?;

    let is_manager = match body.role.as_str() {
        "manager" => true,
        "worker" => false,
        other => {
            return Err(ApiError::BadRequest(format!("unknown role '{other}' (worker|manager)")));
        }
    };
    let local_ctx = state.resolve_server(None).await?;
    let tokens_res = local_ctx.docker().swarm_join_tokens().await;
    local_ctx.close().await;
    let (worker_token, manager_token) = tokens_res?;
    let token = if is_manager { manager_token } else { worker_token };

    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &body.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", body.server_id)))?;

    if server.server_id == "local" {
        return Err(ApiError::BadRequest(
            "cannot add the local server to its own swarm".to_string(),
        ));
    }

    let known_hosts_path =
        oxploy_infra::ssh::SshClient::default_known_hosts_path(&state.config.data_dir);
    let client = oxploy_infra::ssh::SshPool::global()
        .acquire_for_server(&state.db, &server.server_id, &known_hosts_path)
        .await
        .map_err(|e| ApiError::Internal(format!("SSH connection failed: {e}")))?;

    // Join address: the LOCAL manager address as reachable FROM the target
    // server (fix 17-3: defaulting to 127.0.0.1 made the remote worker
    // join itself). Env override first; otherwise derive the local source
    // IP used to route to the target server (UDP connect trick — no packet
    // is sent, the kernel just resolves the route).
    let join_addr = match std::env::var("OXPLOY_SWARM_ADVERTISE_ADDR") {
        Ok(addr) if !addr.is_empty() => addr,
        _ => local_addr_reachable_from(&server.ip_address).await?,
    };
    let command = format!("docker swarm join --token {token} {join_addr}:2377");

    let executor = oxploy_infra::process::RemoteExecutor::new(&client);
    let output = executor
        .exec(&command)
        .await
        .map_err(|e| ApiError::Internal(format!("remote swarm join failed: {e}")))?;
    if !output.success() {
        return Err(ApiError::Upstream(format!(
            "swarm join on server {} failed: {}",
            body.server_id, output.stderr
        )));
    }

    Ok(Json(serde_json::json!({
        "status": "ok",
        "serverId": body.server_id,
        "role": body.role,
    })))
}

/// Derive the local address used to reach `remote_ip` (fix 17-3).
///
/// Binds a UDP socket and "connects" to the remote — no packets are sent;
/// the kernel resolves the routing table and reports the local source IP
/// for that destination. That address is the one THIS host would use to
/// reach the remote, which usually — but not always — is also routable in
/// reverse (symmetric LAN/VPC: yes; NAT'd or asymmetric routing: no). When
/// it is not reachable from the remote, set OXPLOY_SWARM_ADVERTISE_ADDR
/// (see `add_node`) — the documented escape hatch for NAT'd topologies.
async fn local_addr_reachable_from(remote_ip: &str) -> Result<String, ApiError> {
    let is_ipv6 = remote_ip.contains(':');
    let probe_addr = format!("{remote_ip}:9");
    let socket = tokio::net::UdpSocket::bind(if is_ipv6 { "[::]:0" } else { "0.0.0.0:0" })
        .await
        .map_err(|e| ApiError::Internal(format!("failed to bind probe socket: {e}")))?;
    socket
        .connect(&probe_addr)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to resolve route to {remote_ip}: {e}")))?;
    let local = socket
        .local_addr()
        .map_err(|e| ApiError::Internal(format!("failed to read probe socket address: {e}")))?;
    Ok(local.ip().to_string())
}

#[cfg(test)]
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
            remote_port: None,
            remote_address: "10.0.0.1:2377".into(),
            join_token: "SWMTKN-1-abcdef123456".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_join_cluster_request_validate_empty_remote_address() {
        let req = JoinClusterRequest {
            remote_address: String::new(),
            remote_port: None,
            join_token: "SWMTKN-1-abc".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_empty_join_token() {
        let req = JoinClusterRequest {
            remote_port: None,
            remote_address: "10.0.0.1:2377".into(),
            join_token: String::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_join_cluster_request_validate_both_empty() {
        let req = JoinClusterRequest {
            remote_address: String::new(),
            remote_port: None,
            join_token: String::new(),
        };
        assert!(req.validate().is_err());
    }
}
