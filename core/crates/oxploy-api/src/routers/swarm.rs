//! Docker Swarm service management endpoints.

#![allow(missing_docs)]
use crate::error::{ApiError, swarm_required_error};
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::docker::ServerQuery;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::Serialize;
use tracing::instrument;

/// Paginated query parameters with an optional target `server_id`.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SwarmListQuery {
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

impl SwarmListQuery {
    pub(crate) fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// Swarm service summary.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SwarmServiceSummary {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub replicas: Option<i64>,
    pub desired_replicas: Option<i64>,
    pub update_status: Option<String>,
}

/// Swarm node summary.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SwarmNodeSummary {
    pub id: String,
    pub hostname: Option<String>,
    pub status: Option<String>,
    pub role: Option<String>,
    pub availability: Option<String>,
}

/// List Docker Swarm services.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/services",
    operation_id = "swarm_list_swarm_services",
    tag = "swarm",
    params(SwarmListQuery),
    responses((status = OK, body = PaginatedResponse<SwarmServiceSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_swarm_services(
    auth: AuthUser,
    Query(query): Query<SwarmListQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SwarmServiceSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let services_res = ctx.docker().list_services(None).await;
    ctx.close().await;
    let services = services_res.map_err(swarm_required_error)?;

    let summaries: Vec<SwarmServiceSummary> = services
        .into_iter()
        .map(|svc| {
            let spec = svc.spec.as_ref();
            let task_template = spec.and_then(|s| s.task_template.as_ref());
            let container_spec = task_template.and_then(|t| t.container_spec.as_ref());
            let image = container_spec.and_then(|c| c.image.clone());

            let mode = spec.and_then(|s| s.mode.as_ref());
            let replicas = mode.and_then(|m| m.replicated.as_ref()).and_then(|r| r.replicas);

            let desired_replicas = replicas;

            let update_status = svc.update_status.as_ref().map(|u| {
                let state_str = u
                    .state
                    .map_or_else(|| "unknown".to_string(), |s| format!("{s:?}").to_lowercase());
                format!(
                    "{state_str} (started: {})",
                    // BollardDate is cfg'd in bollard's generated types
                    // (OffsetDateTime with the `time` feature, String
                    // without), and feature unification picks differently
                    // per build, so the fully qualified Display call is the
                    // one form that compiles and stays clippy-clean in both.
                    u.started_at
                        .as_ref()
                        .map_or_else(|| "unknown".to_string(), ToString::to_string),
                )
            });

            SwarmServiceSummary {
                id: svc.id.unwrap_or_default(),
                name: spec.and_then(|s| s.name.clone()).unwrap_or_default(),
                image,
                replicas: None, // would need list_tasks to get actual running count
                desired_replicas,
                update_status,
            }
        })
        .collect();

    let params = query.pagination();
    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// List Docker Swarm nodes.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/nodes",
    operation_id = "swarm_list_swarm_nodes",
    tag = "swarm",
    params(SwarmListQuery),
    responses((status = OK, body = PaginatedResponse<SwarmNodeSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_swarm_nodes(
    auth: AuthUser,
    Query(query): Query<SwarmListQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SwarmNodeSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let nodes_res = ctx.docker().list_nodes().await;
    ctx.close().await;
    let nodes = nodes_res.map_err(swarm_required_error)?;

    let summaries: Vec<SwarmNodeSummary> = nodes
        .into_iter()
        .map(|node| {
            let description = node.description.as_ref();
            let hostname = description.and_then(|d| d.hostname.clone());

            let status =
                node.status.as_ref().and_then(|s| s.state).map(|s| format!("{s:?}").to_lowercase());

            let role =
                node.spec.as_ref().and_then(|s| s.role).map(|r| format!("{r:?}").to_lowercase());

            let availability = node
                .spec
                .as_ref()
                .and_then(|s| s.availability)
                .map(|a| format!("{a:?}").to_lowercase());

            SwarmNodeSummary {
                id: node.id.unwrap_or_default(),
                hostname,
                status,
                role,
                availability,
            }
        })
        .collect();

    let params = query.pagination();
    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// Request body for deploying a Swarm service.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeploySwarmRequest {
    pub service_name: String,
    pub image: String,
}

/// Deploy a Docker Swarm service.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/swarm/deploy",
    operation_id = "swarm_deploy_swarm_service",
    tag = "swarm",
    params(ServerQuery),
    request_body = DeploySwarmRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy_swarm_service(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<DeploySwarmRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    use bollard::models::{ServiceSpec, ServiceSpecMode, ServiceSpecModeReplicated, TaskSpec};

    let task_spec = TaskSpec {
        container_spec: Some(bollard::models::TaskSpecContainerSpec {
            image: Some(body.image.clone()),
            ..Default::default()
        }),
        ..Default::default()
    };

    let service_spec = ServiceSpec {
        name: Some(body.service_name.clone()),
        task_template: Some(task_spec),
        mode: Some(ServiceSpecMode {
            replicated: Some(ServiceSpecModeReplicated { replicas: Some(1) }),
            ..Default::default()
        }),
        ..Default::default()
    };

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let create_res = ctx.docker().create_service(service_spec).await;
    ctx.close().await;
    let response = create_res.map_err(swarm_required_error)?;

    tracing::info!(
        service_id = ?response.id,
        service_name = %body.service_name,
        "Swarm service deployed"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "service_id": response.id,
        "service_name": body.service_name,
        "message": "Swarm service deployed successfully",
    })))
}

// ---------------------------------------------------------------------------
// Inspection (servers-monitoring task 8)
// ---------------------------------------------------------------------------

/// Inspect a single Swarm node (status, role, resources, labels).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/nodes/{node_id}",
    operation_id = "swarm_get_node_info",
    tag = "swarm",
    params(("node_id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_node_info(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    axum::extract::Path(node_id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let node_res = ctx.docker().inspect_node(&node_id).await;
    ctx.close().await;
    let node = node_res?;
    Ok(Json(serde_json::to_value(&node).unwrap_or_default()))
}

/// List the Swarm services currently running on a node (via its tasks).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/nodes/{node_id}/apps",
    operation_id = "swarm_get_node_apps",
    tag = "swarm",
    params(("node_id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_node_apps(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    axum::extract::Path(node_id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let mut filters = std::collections::HashMap::new();
    filters.insert("node".to_string(), vec![node_id.clone()]);
    let tasks = match ctx.docker().list_tasks(Some(filters)).await {
        Ok(tasks) => tasks,
        Err(e) => {
            ctx.close().await;
            return Err(e.into());
        }
    };

    // Distinct services with running/recent tasks on this node.
    let mut apps: Vec<serde_json::Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for task in &tasks {
        let Some(service_id) = &task.service_id else { continue };
        if !seen.insert(service_id.clone()) {
            continue;
        }
        let service_name = ctx
            .docker()
            .inspect_service(service_id)
            .await
            .ok()
            .and_then(|s| s.spec.and_then(|spec| spec.name))
            .unwrap_or_else(|| service_id.clone());
        let state_str = task
            .status
            .as_ref()
            .and_then(|s| s.state)
            .map_or_else(|| "unknown".to_string(), |s| format!("{s:?}").to_lowercase());
        apps.push(serde_json::json!({
            "serviceId": service_id,
            "serviceName": service_name,
            "taskState": state_str,
        }));
    }
    ctx.close().await;

    Ok(Json(serde_json::json!({ "nodeId": node_id, "apps": apps })))
}

/// Inspect a Swarm application (service): spec + task states + slots.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/apps/{service_id}",
    operation_id = "swarm_get_app_info",
    tag = "swarm",
    params(("service_id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_app_info(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    axum::extract::Path(service_id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let service = match ctx.docker().inspect_service(&service_id).await {
        Ok(service) => service,
        Err(e) => {
            ctx.close().await;
            return Err(e.into());
        }
    };
    let mut filters = std::collections::HashMap::new();
    filters.insert("service".to_string(), vec![service_id.clone()]);
    let tasks = match ctx.docker().list_tasks(Some(filters)).await {
        Ok(tasks) => tasks,
        Err(e) => {
            ctx.close().await;
            return Err(e.into());
        }
    };
    ctx.close().await;

    let task_summaries: Vec<serde_json::Value> = tasks
        .iter()
        .map(|t| {
            serde_json::json!({
                "id": t.id,
                "slot": t.slot,
                "nodeId": t.node_id,
                "state": t.status.as_ref().and_then(|s| s.state)
                    .map(|s| format!("{s:?}").to_lowercase()),
            })
        })
        .collect();

    let spec_json = serde_json::to_value(&service.spec).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "serviceId": service.id,
        "spec": spec_json,
        "tasks": task_summaries,
    })))
}

/// Get container stats for a Swarm application's running tasks.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/apps/{service_id}/stats",
    operation_id = "swarm_get_app_stats",
    tag = "swarm",
    params(("service_id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_app_stats(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    axum::extract::Path(service_id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let mut filters = std::collections::HashMap::new();
    filters.insert("service".to_string(), vec![service_id.clone()]);
    let tasks = match ctx.docker().list_tasks(Some(filters)).await {
        Ok(tasks) => tasks,
        Err(e) => {
            ctx.close().await;
            return Err(e.into());
        }
    };

    let mut stats = Vec::new();
    for task in &tasks {
        let Some(container_id) = task
            .status
            .as_ref()
            .and_then(|s| s.container_status.as_ref())
            .and_then(|c| c.container_id.clone())
        else {
            continue;
        };
        if let Some(m) =
            oxploy_monitoring::metrics::collect_one(ctx.docker().bollard(), &container_id).await
        {
            stats.push(serde_json::json!({
                "containerId": m.container_id,
                "name": m.name,
                "cpuPercent": m.cpu_percent,
                "memoryBytes": m.memory_bytes,
                "memoryLimitBytes": m.memory_limit_bytes,
                "networkRxBytes": m.network_rx_bytes,
                "networkTxBytes": m.network_tx_bytes,
            }));
        }
    }
    ctx.close().await;

    Ok(Json(serde_json::json!({ "serviceId": service_id, "stats": stats })))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- SwarmServiceSummary (Serialize) ----

    #[test]
    fn test_swarm_service_summary_serialize_full() {
        let s = SwarmServiceSummary {
            id: "svc-abc123".into(),
            name: "web-app".into(),
            image: Some("nginx:1.25".into()),
            replicas: Some(3),
            desired_replicas: Some(3),
            update_status: Some("updating (started: 2025-06-15T10:00:00Z)".into()),
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["id"], "svc-abc123");
        assert_eq!(json["name"], "web-app");
        assert_eq!(json["image"], "nginx:1.25");
        assert_eq!(json["replicas"], 3);
        assert_eq!(json["desired_replicas"], 3);
        assert_eq!(json["update_status"], "updating (started: 2025-06-15T10:00:00Z)");
    }

    #[test]
    fn test_swarm_service_summary_serialize_minimal() {
        let s = SwarmServiceSummary {
            id: "svc-min".into(),
            name: "minimal".into(),
            image: None,
            replicas: None,
            desired_replicas: None,
            update_status: None,
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["image"], serde_json::Value::Null);
        assert_eq!(json["replicas"], serde_json::Value::Null);
        assert_eq!(json["desired_replicas"], serde_json::Value::Null);
        assert_eq!(json["update_status"], serde_json::Value::Null);
    }

    // ---- SwarmNodeSummary (Serialize) ----

    #[test]
    fn test_swarm_node_summary_serialize_full() {
        let n = SwarmNodeSummary {
            id: "node-xyz".into(),
            hostname: Some("worker-01".into()),
            status: Some("ready".into()),
            role: Some("worker".into()),
            availability: Some("active".into()),
        };
        let json = serde_json::to_value(&n).expect("serialize");
        assert_eq!(json["id"], "node-xyz");
        assert_eq!(json["hostname"], "worker-01");
        assert_eq!(json["status"], "ready");
        assert_eq!(json["role"], "worker");
        assert_eq!(json["availability"], "active");
    }

    #[test]
    fn test_swarm_node_summary_serialize_minimal() {
        let n = SwarmNodeSummary {
            id: "node-empty".into(),
            hostname: None,
            status: None,
            role: None,
            availability: None,
        };
        let json = serde_json::to_value(&n).expect("serialize");
        assert_eq!(json["hostname"], serde_json::Value::Null);
        assert_eq!(json["status"], serde_json::Value::Null);
        assert_eq!(json["role"], serde_json::Value::Null);
        assert_eq!(json["availability"], serde_json::Value::Null);
    }

    // ---- DeploySwarmRequest (Deserialize) ----

    #[test]
    fn test_deploy_swarm_request_deserialize() {
        let raw = r#"{"service_name":"web-app","image":"nginx:latest"}"#;
        let req: DeploySwarmRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.service_name, "web-app");
        assert_eq!(req.image, "nginx:latest");
    }

    #[test]
    fn test_deploy_swarm_request_deserialize_with_tag() {
        let raw = r#"{"service_name":"api","image":"myregistry.com/api:v2.1.0"}"#;
        let req: DeploySwarmRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.service_name, "api");
        assert_eq!(req.image, "myregistry.com/api:v2.1.0");
    }
}
