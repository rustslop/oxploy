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
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[utoipa::path(
    get,
    path = "/cluster/status",
    operation_id = "cluster_cluster_status",
    tag = "cluster",
    params(ServerQuery),
    responses((status = OK, body = ClusterStatusResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cluster_status(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<ClusterStatusResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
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
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/cluster/join",
    operation_id = "cluster_join_cluster",
    tag = "cluster",
    params(ServerQuery),
    request_body = JoinClusterRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn join_cluster(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<JoinClusterRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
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
#[utoipa::path(
    post,
    path = "/cluster/leave",
    operation_id = "cluster_leave_cluster",
    tag = "cluster",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn leave_cluster(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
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

/// The body of `POST /cluster/nodes`: what `docker node update` changes on a
/// node. At least one of the fields after `node_id` has to be given.
#[derive(Debug, serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateNodeRequest {
    #[garde(length(min = 1, max = 255))]
    pub node_id: String,
    /// `active`, `pause` or `drain`. A drained node is given no more tasks
    /// and the ones it runs are moved to other nodes.
    #[garde(skip)]
    pub availability: Option<String>,
    /// `worker` or `manager`.
    #[garde(skip)]
    pub role: Option<String>,
    /// Labels to add or to change, by key.
    #[garde(skip)]
    #[serde(default)]
    pub label_add: std::collections::BTreeMap<String, String>,
    /// Labels to remove, by key.
    #[garde(skip)]
    #[serde(default)]
    pub label_rm: Vec<String>,
}

/// A node as `POST /cluster/nodes` leaves it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct UpdatedNode {
    /// The id of the node.
    pub node_id: String,
    /// Its hostname.
    pub hostname: Option<String>,
    /// `worker` or `manager`.
    pub role: Option<String>,
    /// `active`, `pause` or `drain`.
    pub availability: Option<String>,
    /// Its labels.
    pub labels: std::collections::BTreeMap<String, String>,
}

/// Update a Swarm node: its availability, its role and its labels, in one
/// change Docker takes under the version it holds for the node.
///
/// Draining a node moves its tasks to other nodes; promoting a worker makes
/// it a manager. A value Docker does not know, or a request that asks for no
/// change, is a `422`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cluster/nodes",
    operation_id = "cluster_update_node",
    tag = "cluster",
    params(ServerQuery),
    request_body = UpdateNodeRequest,
    responses((status = OK, body = UpdatedNode)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_node(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<UpdateNodeRequest>,
) -> Result<Json<UpdatedNode>, ApiError> {
    use bollard::models::{NodeSpecAvailabilityEnum, NodeSpecRoleEnum};

    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;

    let availability = match body.availability.as_deref().map(str::trim) {
        None => None,
        Some("active") => Some(NodeSpecAvailabilityEnum::ACTIVE),
        Some("pause") => Some(NodeSpecAvailabilityEnum::PAUSE),
        Some("drain") => Some(NodeSpecAvailabilityEnum::DRAIN),
        Some(other) => {
            return Err(super::field_validation_error(
                "availability",
                format!("must be active, pause or drain, not {other:?}"),
            ));
        }
    };
    let role = match body.role.as_deref().map(str::trim) {
        None => None,
        Some("worker") => Some(NodeSpecRoleEnum::WORKER),
        Some("manager") => Some(NodeSpecRoleEnum::MANAGER),
        Some(other) => {
            return Err(super::field_validation_error(
                "role",
                format!("must be worker or manager, not {other:?}"),
            ));
        }
    };
    if availability.is_none()
        && role.is_none()
        && body.label_add.is_empty()
        && body.label_rm.is_empty()
    {
        return Err(super::field_validation_error(
            "availability",
            format!(
                "nothing is asked of node {}: give availability, role, label_add or label_rm",
                body.node_id
            ),
        ));
    }
    for (key, value) in &body.label_add {
        super::swarm_resources::check_label(key, value)?;
    }
    for key in &body.label_rm {
        super::swarm_resources::check_label(key, "")?;
    }

    let update = oxploy_infra::docker::NodeUpdate {
        availability,
        role,
        labels_added: body.label_add.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        labels_removed: body.label_rm,
    };
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let updated = ctx.docker().update_node(&body.node_id, &update).await;
    ctx.close().await;
    let node = updated.map_err(super::swarm_resources::docker_error)?;

    let spec = node.spec.as_ref();
    let labels = spec
        .and_then(|spec| spec.labels.as_ref())
        .map_or_default(|labels| labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    tracing::info!(
        node_id = %body.node_id,
        role = ?spec.and_then(|spec| spec.role),
        availability = ?spec.and_then(|spec| spec.availability),
        "updated Swarm node via API"
    );
    Ok(Json(UpdatedNode {
        node_id: body.node_id,
        hostname: node.description.as_ref().and_then(|d| d.hostname.clone()),
        role: spec.and_then(|spec| spec.role).map(|r| format!("{r:?}").to_lowercase()),
        availability: spec
            .and_then(|spec| spec.availability)
            .map(|a| format!("{a:?}").to_lowercase()),
        labels,
    }))
}

/// Query parameters for node removal.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct RemoveNodeParams {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Remove a drained worker node from the Swarm.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/cluster/nodes/{node_id}",
    operation_id = "cluster_remove_node",
    tag = "cluster",
    params(("node_id" = String, Path), RemoveNodeParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_node(
    auth: AuthUser,
    State(state): State<AppState>,
    axum::extract::Path(node_id): axum::extract::Path<String>,
    Query(params): Query<RemoveNodeParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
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
#[utoipa::path(
    get,
    path = "/cluster/join-tokens",
    operation_id = "cluster_join_tokens",
    tag = "cluster",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn join_tokens(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let tokens_res = ctx.docker().swarm_join_tokens().await;
    ctx.close().await;
    let (worker, manager) = tokens_res?;
    Ok(Json(serde_json::json!({"worker": worker, "manager": manager})))
}

/// Request body for adding a node from a stored remote server.
#[derive(Debug, serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/cluster/add-node",
    operation_id = "cluster_add_node",
    tag = "cluster",
    request_body = AddNodeRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AddNodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    crate::tenancy::require_named_server(&auth, &state.db, Some(&body.server_id)).await?;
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

/// The body of `POST /cluster/add-manager`.
#[derive(Debug, serde::Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AddManagerRequest {
    #[garde(length(min = 1, max = 255))]
    pub remote_address: String,
    /// Swarm port on the manager. Docker's default applies when not set.
    #[garde(skip)]
    pub remote_port: Option<u16>,
    /// The manager join token of that Swarm, as `GET /cluster/join-tokens`
    /// gives it.
    #[garde(length(min = 1, max = 255))]
    pub join_token: String,
}

/// How long the node is given to settle in the Swarm after it joined before
/// its role is read.
const MANAGER_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Add a manager to a Swarm: the server joins the Swarm at `remote_address`
/// with the manager join token.
///
/// Taken from `implementation` and brought under `ServerContext`, so that
/// `server_id` names the server that joins: a remote one over its session,
/// or the panel host when none is given. The role is read from the daemon
/// after the join. Where the token was a worker's, the node joined as a
/// worker and cannot be taken out again by this route, so the answer is
/// `409` saying what happened and how to promote the node.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cluster/add-manager",
    operation_id = "cluster_add_manager",
    tag = "cluster",
    params(ServerQuery),
    request_body = AddManagerRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_manager(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<AddManagerRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use bollard::models::LocalNodeState;

    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    let remote = body
        .remote_port
        .map_or_else(|| body.remote_address.clone(), |p| format!("{}:{p}", body.remote_address));

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let joined = ctx.docker().join_swarm(&remote, &body.join_token).await;
    ctx.close().await;
    joined?;

    let deadline = tokio::time::Instant::now() + MANAGER_SETTLE;
    let mut control_available;
    loop {
        let ctx = state.resolve_server(server.server_id.as_deref()).await?;
        let info = ctx.docker().inspect_system().await;
        ctx.close().await;
        let info = info.map_err(super::swarm_resources::docker_error)?;
        let swarm = info.swarm;
        let active = swarm
            .as_ref()
            .is_some_and(|swarm| swarm.local_node_state == Some(LocalNodeState::ACTIVE));
        control_available =
            swarm.as_ref().and_then(|swarm| swarm.control_available).unwrap_or(false);
        if active || tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }

    let server_named = server.server_id.as_deref().filter(|id| !id.is_empty()).unwrap_or("local");
    if !control_available {
        return Err(ApiError::Conflict(format!(
            "server {server_named} joined the Swarm at {remote} as a worker: the token was a worker \
             join token. To make it a manager, update it with role manager through POST /cluster/nodes \
             from a manager of the Swarm"
        )));
    }
    Ok(Json(serde_json::json!({
        "status": "ok",
        "server_id": server_named,
        "role": "manager",
    })))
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
