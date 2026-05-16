//! Docker Swarm service management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::Serialize;
use tracing::instrument;

/// Swarm service summary.
#[derive(Debug, Serialize)]
pub struct SwarmServiceSummary {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub replicas: Option<i64>,
    pub desired_replicas: Option<i64>,
    pub update_status: Option<String>,
}

/// Swarm node summary.
#[derive(Debug, Serialize)]
pub struct SwarmNodeSummary {
    pub id: String,
    pub hostname: Option<String>,
    pub status: Option<String>,
    pub role: Option<String>,
    pub availability: Option<String>,
}

/// List Docker Swarm services.
#[instrument(skip_all)]
pub async fn list_swarm_services(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SwarmServiceSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let services = state.docker.list_services(None).await?;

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
                    u.started_at.as_ref().map_or_else(|| "unknown".to_string(), |d| d.to_string()),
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

    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// List Docker Swarm nodes.
#[instrument(skip_all)]
pub async fn list_swarm_nodes(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SwarmNodeSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let nodes = state.docker.list_nodes().await?;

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

    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// Request body for deploying a Swarm service.
#[derive(Debug, serde::Deserialize)]
pub struct DeploySwarmRequest {
    pub service_name: String,
    pub image: String,
}

/// Deploy a Docker Swarm service.
#[instrument(skip_all)]
pub async fn deploy_swarm_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeploySwarmRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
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

    let response = state.docker.create_service(service_spec).await?;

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

/// Detailed node info.
#[derive(Debug, Serialize)]
pub struct SwarmNodeDetail {
    pub id: String,
    pub hostname: Option<String>,
    pub status: Option<String>,
    pub role: Option<String>,
    pub availability: Option<String>,
    pub engine_version: Option<String>,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub cpus: Option<i64>,
    pub memory: Option<u64>,
    pub docker_root_dir: Option<String>,
    pub labels: Vec<(String, String)>,
}

/// Get detailed information about a single Swarm node.
#[instrument(skip_all)]
pub async fn get_swarm_node(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SwarmNodeDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let nodes = state.docker.list_nodes().await?;
    let node = nodes
        .into_iter()
        .find(|n| n.id.as_deref() == Some(id.as_str()))
        .ok_or_else(|| ApiError::NotFound(format!("swarm node {id} not found")))?;

    let description = node.description.as_ref();
    let hostname = description.and_then(|d| d.hostname.clone());
    let status =
        node.status.as_ref().and_then(|s| s.state).map(|s| format!("{s:?}").to_lowercase());
    let role = node.spec.as_ref().and_then(|s| s.role).map(|r| format!("{r:?}").to_lowercase());
    let availability =
        node.spec.as_ref().and_then(|s| s.availability).map(|a| format!("{a:?}").to_lowercase());

    let engine = description.and_then(|d| d.engine.as_ref());
    let engine_version = engine.and_then(|e| e.engine_version.clone());
    let os = description.and_then(|d| d.platform.as_ref()).and_then(|p| p.os.clone());
    let arch = description.and_then(|d| d.platform.as_ref()).and_then(|p| p.architecture.clone());
    let docker_root_dir: Option<String> = None; // not available on EngineDescription

    let resources = description.and_then(|d| d.resources.as_ref());
    let nanos_cpus = resources.and_then(|r| r.nano_cpus);
    let memory_bytes = resources.and_then(|r| r.memory_bytes);

    let labels = node
        .spec
        .as_ref()
        .and_then(|s| s.labels.as_ref())
        .map(|l| l.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    Ok(Json(SwarmNodeDetail {
        id: node.id.unwrap_or_default(),
        hostname,
        status,
        role,
        availability,
        engine_version,
        os,
        arch,
        cpus: nanos_cpus.map(|n| n / 1_000_000_000),
        memory: memory_bytes.map(|m| m as u64),
        docker_root_dir,
        labels,
    }))
}

/// Container summary on a node.
#[derive(Debug, Serialize)]
pub struct NodeAppSummary {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub state: Option<String>,
    pub status: Option<String>,
}

/// Get applications/containers running on a specific Swarm node.
#[instrument(skip_all)]
pub async fn get_node_apps(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<NodeAppSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let containers = state.docker.list_containers().await?;

    let apps: Vec<NodeAppSummary> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .and_then(|l| l.get("com.docker.swarm.node.id"))
                .map_or(false, |v| v == &id)
        })
        .map(|c| NodeAppSummary {
            id: c.id.unwrap_or_default(),
            name: c.names.and_then(|n| n.first().cloned()).unwrap_or_default(),
            image: c.image,
            state: c.state.map(|s| format!("{s}")),
            status: c.status,
        })
        .collect();

    Ok(Json(apps))
}

/// Container info for a service.
#[derive(Debug, Serialize)]
pub struct ServiceContainerSummary {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub state: Option<String>,
    pub status: Option<String>,
    pub node_id: Option<String>,
}

/// Get containers for a specific Swarm service.
#[instrument(skip_all)]
pub async fn get_service_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<Vec<ServiceContainerSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let containers = state.docker.list_containers().await?;

    let svc_containers: Vec<ServiceContainerSummary> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .and_then(|l| l.get("com.docker.swarm.service.name"))
                .map_or(false, |v| v == &name)
        })
        .map(|c| ServiceContainerSummary {
            id: c.id.unwrap_or_default(),
            name: c.names.and_then(|n| n.first().cloned()).unwrap_or_default(),
            image: c.image,
            state: c.state.map(|s| format!("{s}")),
            status: c.status,
            node_id: c.labels.as_ref().and_then(|l| l.get("com.docker.swarm.node.id").cloned()),
        })
        .collect();

    Ok(Json(svc_containers))
}

/// Get container stats/infos for all services on the Swarm.
///
/// Maps to: `dokploy/server/api/routers/swarm.ts` -> `getAppInfos`
///
/// Returns a summary of all Swarm containers with their images, states,
/// and basic resource info (from inspect, not live stats).
#[instrument(skip_all)]
pub async fn get_app_infos(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let containers = state.docker.list_containers().await?;

    let infos: Vec<serde_json::Value> = containers
        .iter()
        .map(|c| {
            serde_json::json!({
                "id": c.id,
                "name": c.names.as_ref().and_then(|n| n.first()).unwrap_or(&String::new()),
                "image": c.image,
                "state": c.state,
                "status": c.status,
                "labels": c.labels,
            })
        })
        .collect();

    Ok(Json(infos))
}

/// Container stats for a specific Swarm service.
///
/// Returns resource usage (CPU, memory, network I/O) for containers
/// belonging to the specified Swarm service.
#[derive(Debug, Serialize)]
pub struct ContainerStatsSummary {
    pub container_id: String,
    pub name: String,
    pub cpu_percent: Option<f64>,
    pub memory_usage: Option<u64>,
    pub memory_limit: Option<u64>,
    pub network_rx_bytes: Option<u64>,
    pub network_tx_bytes: Option<u64>,
}

/// Get container stats for a specific Swarm service.
#[instrument(skip_all)]
pub async fn get_container_stats(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(service_name): Path<String>,
) -> Result<Json<Vec<ContainerStatsSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let containers = state.docker.list_containers().await?;

    let svc_containers: Vec<_> = containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .and_then(|l| l.get("com.docker.swarm.service.name"))
                .map_or(false, |v| v == &service_name)
        })
        .collect();

    let mut stats = Vec::new();

    for container in svc_containers {
        let container_id = match &container.id {
            Some(id) => id.clone(),
            None => continue,
        };
        let container_name = container
            .names
            .and_then(|n| n.first().cloned())
            .unwrap_or_default();

        // The stats method returns a Stream that borrows container_id. We use
        // Box::pin to get a pinned borrow that we can poll once (stream: false).
        let stat_result = {
            use futures_util::StreamExt;
            let mut stat_stream = Box::pin(state.docker.stats(&container_id));
            stat_stream.next().await
        };

        match stat_result {
            Some(Ok(stat)) => {
                let cpu_percent = stat.cpu_stats.and_then(|cpu| {
                    let usage = cpu.cpu_usage.as_ref()?;
                    let online_cpus = cpu.online_cpus.unwrap_or(1) as f64;
                    let total = usage.total_usage.unwrap_or(0) as f64;
                    let system = cpu.system_cpu_usage.unwrap_or(0) as f64;
                    if system > 0.0 {
                        Some(((total / system) * online_cpus) * 100.0)
                    } else {
                        None
                    }
                });

                let memory_usage = stat.memory_stats.as_ref().and_then(|m| m.usage);
                let memory_limit = stat
                    .memory_stats
                    .as_ref()
                    .and_then(|m| m.limit)
                    .filter(|&l| l > 0);

                let (rx, tx) = stat
                    .networks
                    .as_ref()
                    .map(|nets| {
                        let mut rx: u64 = 0;
                        let mut tx: u64 = 0;
                        for net in nets.values() {
                            rx += net.rx_bytes.unwrap_or(0);
                            tx += net.tx_bytes.unwrap_or(0);
                        }
                        (Some(rx), Some(tx))
                    })
                    .unwrap_or((None, None));

                stats.push(ContainerStatsSummary {
                    name: container_name,
                    container_id: container_id.clone(),
                    cpu_percent,
                    memory_usage,
                    memory_limit,
                    network_rx_bytes: rx,
                    network_tx_bytes: tx,
                });
            }
            Some(Err(e)) => {
                tracing::warn!(container_id = %container_id, error = %e, "failed to get container stats");
            }
            None => {
                tracing::warn!(container_id = %container_id, "container stats stream ended unexpectedly");
            }
        }
    }

    Ok(Json(stats))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
