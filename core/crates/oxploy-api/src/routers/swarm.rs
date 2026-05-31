//! Docker Swarm service management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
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

// ---------------------------------------------------------------------------
// Service scaling
// ---------------------------------------------------------------------------

/// Request body for scaling a Swarm service.
#[derive(Debug, serde::Deserialize, garde::Validate)]
pub struct ScaleServiceRequest {
    /// Target number of replicas. Must be >= 0.
    /// 0 stops the service; 1+ sets the desired replica count.
    #[garde(range(min = 0, max = 1000))]
    pub replicas: u64,
}

/// Scale a Swarm service to N replicas.
///
/// This fetches the current service spec, updates the replica count,
/// and applies the change via the Docker service update API.
///
/// Maps to: `docker service scale <serviceName>=<replicas>`
/// Parity: `dokploy/packages/server/src/utils/docker/utils.ts` -> `docker service scale`
#[instrument(skip_all)]
pub async fn scale_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<ScaleServiceRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    body.validate()?;

    state.docker.scale_service(&name, body.replicas).await?;

    tracing::info!(
        service_name = %name,
        replicas = body.replicas,
        "scaled Swarm service via API"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "service_name": name,
        "replicas": body.replicas,
        "message": format!("Service {name} scaled to {} replicas", body.replicas),
    })))
}

/// Start a Swarm service (scale to 1 replica).
///
/// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` -> `startService`
/// Parity: `docker service scale <appName>=1`
#[instrument(skip_all)]
pub async fn start_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    state.docker.scale_service(&name, 1).await?;

    tracing::info!(service_name = %name, "started Swarm service via API (scale to 1)");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "service_name": name,
        "message": format!("Service {name} started"),
    })))
}

/// Stop a Swarm service (scale to 0 replicas).
///
/// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` -> `stopService`
/// Parity: `docker service scale <appName>=0`
#[instrument(skip_all)]
pub async fn stop_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    state.docker.scale_service(&name, 0).await?;

    tracing::info!(service_name = %name, "stopped Swarm service via API (scale to 0)");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "service_name": name,
        "message": format!("Service {name} stopped"),
    })))
}

/// Detailed service inspection response.
#[derive(Debug, Serialize)]
pub struct ServiceDetail {
    /// Service ID.
    pub id: String,
    /// Service name.
    pub name: String,
    /// Container image.
    pub image: Option<String>,
    /// Current mode (replicated or global).
    pub mode: Option<String>,
    /// Desired replicas (for replicated services).
    pub replicas: Option<i64>,
    /// Update status message.
    pub update_status: Option<String>,
    /// Service creation timestamp.
    pub created_at: Option<String>,
    /// Service last update timestamp.
    pub updated_at: Option<String>,
    /// Service labels.
    pub labels: Vec<(String, String)>,
}

/// Inspect a single Swarm service.
///
/// Returns detailed information about the service including mode,
/// replicas, timestamps, and labels.
#[instrument(skip_all)]
pub async fn inspect_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<ServiceDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let svc = state.docker.inspect_service(&name).await?;

    let spec = svc.spec.as_ref();
    let task_template = spec.and_then(|s| s.task_template.as_ref());
    let container_spec = task_template.and_then(|t| t.container_spec.as_ref());
    let image = container_spec.and_then(|c| c.image.clone());

    let mode_spec = spec.and_then(|s| s.mode.as_ref());
    let (mode, replicas) = if let Some(m) = mode_spec {
        if let Some(r) = &m.replicated {
            (Some("replicated".to_string()), r.replicas)
        } else if m.global.is_some() {
            (Some("global".to_string()), None)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let update_status = svc.update_status.as_ref().map(|u| {
        let state_str = u
            .state
            .map_or_else(|| "unknown".to_string(), |s| format!("{s:?}").to_lowercase());
        format!(
            "{state_str} (started: {})",
            u.started_at.as_ref().map_or_else(|| "unknown".to_string(), |d| d.to_string()),
        )
    });

    let labels = spec
        .and_then(|s| s.labels.as_ref())
        .map(|l| l.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    Ok(Json(ServiceDetail {
        id: svc.id.unwrap_or_default(),
        name: spec.and_then(|s| s.name.clone()).unwrap_or_default(),
        image,
        mode,
        replicas,
        update_status,
        created_at: svc.created_at.map(|d| d.to_string()),
        updated_at: svc.updated_at.map(|d| d.to_string()),
        labels,
    }))
}

/// Service task summary (for monitoring service health).
#[derive(Debug, Serialize)]
pub struct ServiceTaskSummary {
    /// Task ID.
    pub id: String,
    /// Node ID where the task is running.
    pub node_id: Option<String>,
    /// Task state (running, failed, etc.).
    pub state: Option<String>,
    /// Task status message.
    pub status_message: Option<String>,
    /// Container ID (if available).
    pub container_id: Option<String>,
    /// Slot (for replicated services).
    pub slot: Option<i64>,
}

/// List tasks for a specific Swarm service.
///
/// Useful for monitoring service health and seeing which tasks are
/// running, pending, or failed.
#[instrument(skip_all)]
pub async fn list_service_tasks(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<Vec<ServiceTaskSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let mut filters = std::collections::HashMap::new();
    filters.insert("service".to_string(), vec![name.clone()]);
    filters.insert("desired-state".to_string(), vec!["running".to_string()]);

    let tasks = state.docker.list_tasks(Some(filters)).await?;

    let summaries: Vec<ServiceTaskSummary> = tasks
        .into_iter()
        .map(|task| {
            let state = task
                .status
                .as_ref()
                .and_then(|s| s.state)
                .map(|s| format!("{s:?}").to_lowercase());
            let status_message = task.status.as_ref().and_then(|s| s.message.clone());
            let container_id = task
                .status
                .as_ref()
                .and_then(|s| s.container_status.as_ref())
                .and_then(|c| c.container_id.clone());
            let node_id = task.node_id.clone();
            let slot = task.slot;

            ServiceTaskSummary {
                id: task.id.unwrap_or_default(),
                node_id,
                state,
                status_message,
                container_id,
                slot,
            }
        })
        .collect();

    Ok(Json(summaries))
}

/// Remove a Swarm service.
///
/// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` -> `removeService`
#[instrument(skip_all)]
pub async fn delete_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    state.docker.remove_service(&name).await?;

    tracing::info!(service_name = %name, "removed Swarm service via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "service_name": name,
        "message": format!("Service {name} removed"),
    })))
}

// ---------------------------------------------------------------------------
// Task inspection and listing
// ---------------------------------------------------------------------------

/// Detailed task information.
#[derive(Debug, Serialize)]
pub struct TaskDetail {
    /// Task ID.
    pub id: String,
    /// Task name (e.g. "web-app.1").
    pub name: Option<String>,
    /// Service ID this task belongs to.
    pub service_id: Option<String>,
    /// Node ID where the task is running.
    pub node_id: Option<String>,
    /// Slot number (for replicated services).
    pub slot: Option<i64>,
    /// Desired state (what the scheduler wants).
    pub desired_state: Option<String>,
    /// Current state (what the task actually is).
    pub state: Option<String>,
    /// Status message from Docker.
    pub status_message: Option<String>,
    /// Error message (if task failed).
    pub error: Option<String>,
    /// Container ID (if task has a container).
    pub container_id: Option<String>,
    /// Container PID (if task has a running container).
    pub container_pid: Option<i64>,
    /// Container exit code (if task terminated).
    pub container_exit_code: Option<i64>,
    /// Task labels.
    pub labels: Vec<(String, String)>,
    /// Version index.
    pub version: Option<i64>,
    /// Creation timestamp.
    pub created_at: Option<String>,
    /// Last update timestamp.
    pub updated_at: Option<String>,
}

/// Inspect a single Docker Swarm task by ID.
///
/// Returns the full task state including current/desired state, container
/// status, error messages, and scheduling information.
///
/// Maps to: Docker API `GET /tasks/{id}`
#[instrument(skip_all)]
pub async fn inspect_task(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TaskDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let task = state.docker.inspect_task(&id).await.map_err(|e| {
        if let oxploy_infra::error::InfraError::Docker(ref err) = e {
            // bollard returns a DockerResponseError with status code for 404s
            let err_str = err.to_string();
            if err_str.contains("404") || err_str.contains("not found") || err_str.contains("no such") {
                return ApiError::NotFound(format!("task {id} not found"));
            }
        }
        ApiError::from(e)
    })?;

    let status = task.status.as_ref();
    let state = status.and_then(|s| s.state).map(|s| s.to_string());
    let status_message = status.and_then(|s| s.message.clone());
    let error = status.and_then(|s| s.err.clone());
    let container_status = status.and_then(|s| s.container_status.as_ref());
    let container_id = container_status.and_then(|cs| cs.container_id.clone());
    let container_pid = container_status.and_then(|cs| cs.pid);
    let container_exit_code = container_status.and_then(|cs| cs.exit_code);

    let labels = task
        .labels
        .as_ref()
        .map(|l| l.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    Ok(Json(TaskDetail {
        id: task.id.unwrap_or_default(),
        name: task.name.clone(),
        service_id: task.service_id.clone(),
        node_id: task.node_id.clone(),
        slot: task.slot,
        desired_state: task.desired_state.map(|s| s.to_string()),
        state,
        status_message,
        error,
        container_id,
        container_pid,
        container_exit_code,
        labels,
        version: task.version.and_then(|v| v.index).map(|v| v as i64),
        created_at: task.created_at.map(|d| d.to_string()),
        updated_at: task.updated_at.map(|d| d.to_string()),
    }))
}

/// Query parameters for listing tasks.
#[derive(Debug, serde::Deserialize)]
pub struct ListTasksQuery {
    /// Filter by service name.
    pub service: Option<String>,
    /// Filter by node ID.
    pub node: Option<String>,
    /// Filter by desired state (e.g. "running", "shutdown").
    pub desired_state: Option<String>,
}

/// List all Docker Swarm tasks, optionally filtered.
///
/// Without filters, returns all tasks across all services. Use query
/// parameters to narrow results by service, node, or desired state.
///
/// Maps to: `dokploy/packages/server/src/services/docker.ts` -> `getApplicationInfo`
#[instrument(skip_all)]
pub async fn list_tasks(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListTasksQuery>,
) -> Result<Json<Vec<TaskDetail>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let mut filters = std::collections::HashMap::new();
    if let Some(service) = &query.service {
        filters.insert("service".to_string(), vec![service.clone()]);
    }
    if let Some(node) = &query.node {
        filters.insert("node".to_string(), vec![node.clone()]);
    }
    if let Some(desired_state) = &query.desired_state {
        filters.insert("desired-state".to_string(), vec![desired_state.clone()]);
    }

    let filter_opt = if filters.is_empty() { None } else { Some(filters) };
    let tasks = state.docker.list_tasks(filter_opt).await?;

    let summaries: Vec<TaskDetail> = tasks
        .into_iter()
        .map(|task| {
            let status = task.status.as_ref();
            let state = status.and_then(|s| s.state).map(|s| s.to_string());
            let status_message = status.and_then(|s| s.message.clone());
            let error = status.and_then(|s| s.err.clone());
            let container_status = status.and_then(|s| s.container_status.as_ref());
            let container_id = container_status.and_then(|cs| cs.container_id.clone());
            let container_pid = container_status.and_then(|cs| cs.pid);
            let container_exit_code = container_status.and_then(|cs| cs.exit_code);

            let labels = task
                .labels
                .as_ref()
                .map(|l| l.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default();

            TaskDetail {
                id: task.id.unwrap_or_default(),
                name: task.name.clone(),
                service_id: task.service_id.clone(),
                node_id: task.node_id.clone(),
                slot: task.slot,
                desired_state: task.desired_state.map(|s| s.to_string()),
                state,
                status_message,
                error,
                container_id,
                container_pid,
                container_exit_code,
                labels,
                version: task.version.and_then(|v| v.index).map(|v| v as i64),
                created_at: task.created_at.map(|d| d.to_string()),
                updated_at: task.updated_at.map(|d| d.to_string()),
            }
        })
        .collect();

    Ok(Json(summaries))
}

/// Service health check result.
#[derive(Debug, Serialize)]
pub struct ServiceHealthResponse {
    /// Service name.
    pub service_name: String,
    /// Whether the service is healthy (has running tasks).
    pub healthy: bool,
    /// Descriptive message (present when unhealthy).
    pub message: Option<String>,
    /// Number of running tasks.
    pub running_tasks: usize,
    /// Total tasks across all states.
    pub total_tasks: usize,
    /// Breakdown by task state.
    pub task_states: std::collections::HashMap<String, usize>,
}

/// Check the health of a Swarm service by examining its tasks.
///
/// Returns whether at least one task is running, how many tasks exist
/// in each state, and a summary message.
///
/// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` -> `checkSwarmServiceRunning`
#[instrument(skip_all)]
pub async fn service_health(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<ServiceHealthResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    // Verify the service exists
    let service = state.docker.inspect_service(&name).await?;
    let spec = service.spec.as_ref();
    let mode = spec.and_then(|s| s.mode.as_ref());
    let replicas = mode.and_then(|m| m.replicated.as_ref()).and_then(|r| r.replicas);

    if replicas == Some(0) {
        return Ok(Json(ServiceHealthResponse {
            service_name: name,
            healthy: false,
            message: Some("Service has 0 replicas configured".to_string()),
            running_tasks: 0,
            total_tasks: 0,
            task_states: std::collections::HashMap::new(),
        }));
    }

    // Get all tasks for this service
    let tasks = state.docker.list_service_tasks(&name, None).await?;
    let total_tasks = tasks.len();

    // Count by state
    let mut task_states: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut running_count = 0;

    for task in &tasks {
        if let Some(status) = &task.status {
            if let Some(state) = status.state {
                let state_str = state.to_string();
                if state == bollard::models::TaskState::RUNNING {
                    running_count += 1;
                }
                *task_states.entry(state_str).or_insert(0) += 1;
            }
        }
    }

    let healthy = running_count > 0;
    let message = if healthy {
        None
    } else {
        let state_summary: Vec<String> = task_states
            .iter()
            .map(|(s, c)| format!("{s}: {c}"))
            .collect();
        Some(format!(
            "No running tasks. Task states: {}",
            state_summary.join(", ")
        ))
    };

    Ok(Json(ServiceHealthResponse {
        service_name: name,
        healthy,
        message,
        running_tasks: running_count,
        total_tasks,
        task_states,
    }))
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

    // ---- ScaleServiceRequest (Deserialize + Validate) ----

    #[test]
    fn test_scale_service_request_valid() {
        let raw = r#"{"replicas":5}"#;
        let req: ScaleServiceRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.replicas, 5);
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_scale_service_request_zero() {
        let raw = r#"{"replicas":0}"#;
        let req: ScaleServiceRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.replicas, 0);
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_scale_service_request_one() {
        let raw = r#"{"replicas":1}"#;
        let req: ScaleServiceRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.replicas, 1);
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_scale_service_request_large() {
        let raw = r#"{"replicas":500}"#;
        let req: ScaleServiceRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.replicas, 500);
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_scale_service_request_max_boundary() {
        let raw = r#"{"replicas":1000}"#;
        let req: ScaleServiceRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.replicas, 1000);
        assert!(req.validate().is_ok());
    }

    // ---- ServiceDetail (Serialize) ----

    #[test]
    fn test_service_detail_serialize_full() {
        let d = ServiceDetail {
            id: "svc-id-123".into(),
            name: "my-app".into(),
            image: Some("nginx:latest".into()),
            mode: Some("replicated".into()),
            replicas: Some(3),
            update_status: Some("completed (started: 2025-01-01T00:00:00Z)".into()),
            created_at: Some("2025-01-01T00:00:00Z".into()),
            updated_at: Some("2025-06-15T10:00:00Z".into()),
            labels: vec![("app".into(), "web".into())],
        };
        let json = serde_json::to_value(&d).expect("serialize");
        assert_eq!(json["id"], "svc-id-123");
        assert_eq!(json["name"], "my-app");
        assert_eq!(json["image"], "nginx:latest");
        assert_eq!(json["mode"], "replicated");
        assert_eq!(json["replicas"], 3);
        assert_eq!(json["labels"][0]["0"], "app");
        assert_eq!(json["labels"][0]["1"], "web");
    }

    #[test]
    fn test_service_detail_serialize_minimal() {
        let d = ServiceDetail {
            id: "svc-min".into(),
            name: "".into(),
            image: None,
            mode: None,
            replicas: None,
            update_status: None,
            created_at: None,
            updated_at: None,
            labels: vec![],
        };
        let json = serde_json::to_value(&d).expect("serialize");
        assert_eq!(json["image"], serde_json::Value::Null);
        assert_eq!(json["mode"], serde_json::Value::Null);
        assert_eq!(json["replicas"], serde_json::Value::Null);
        assert_eq!(json["labels"], serde_json::Value::Array(vec![]));
    }

    // ---- ServiceTaskSummary (Serialize) ----

    #[test]
    fn test_service_task_summary_serialize_full() {
        let t = ServiceTaskSummary {
            id: "task-abc".into(),
            node_id: Some("node-xyz".into()),
            state: Some("running".into()),
            status_message: Some("started".into()),
            container_id: Some("container-123".into()),
            slot: Some(1),
        };
        let json = serde_json::to_value(&t).expect("serialize");
        assert_eq!(json["id"], "task-abc");
        assert_eq!(json["node_id"], "node-xyz");
        assert_eq!(json["state"], "running");
        assert_eq!(json["status_message"], "started");
        assert_eq!(json["container_id"], "container-123");
        assert_eq!(json["slot"], 1);
    }

    #[test]
    fn test_service_task_summary_serialize_minimal() {
        let t = ServiceTaskSummary {
            id: "task-min".into(),
            node_id: None,
            state: None,
            status_message: None,
            container_id: None,
            slot: None,
        };
        let json = serde_json::to_value(&t).expect("serialize");
        assert_eq!(json["node_id"], serde_json::Value::Null);
        assert_eq!(json["state"], serde_json::Value::Null);
        assert_eq!(json["slot"], serde_json::Value::Null);
    }

    // ---- ServiceContainerSummary (Serialize) ----

    #[test]
    fn test_service_container_summary_serialize() {
        let c = ServiceContainerSummary {
            id: "ctr-123".into(),
            name: "/my-app.1.abc".into(),
            image: Some("nginx:latest".into()),
            state: Some("running".into()),
            status: Some("Up 2 hours".into()),
            node_id: Some("node-xyz".into()),
        };
        let json = serde_json::to_value(&c).expect("serialize");
        assert_eq!(json["id"], "ctr-123");
        assert_eq!(json["name"], "/my-app.1.abc");
        assert_eq!(json["node_id"], "node-xyz");
    }

    // ---- TaskDetail (Serialize) ----

    #[test]
    fn test_task_detail_serialize_full() {
        let t = TaskDetail {
            id: "task-001".into(),
            name: Some("web-app.1".into()),
            service_id: Some("svc-abc".into()),
            node_id: Some("node-xyz".into()),
            slot: Some(1),
            desired_state: Some("running".into()),
            state: Some("running".into()),
            status_message: Some("started".into()),
            error: None,
            container_id: Some("container-123".into()),
            container_pid: Some(100),
            container_exit_code: Some(0),
            labels: vec![("app".into(), "web".into())],
            version: Some(3),
            created_at: Some("2025-01-01T00:00:00Z".into()),
            updated_at: Some("2025-06-15T10:00:00Z".into()),
        };
        let json = serde_json::to_value(&t).expect("serialize");
        assert_eq!(json["id"], "task-001");
        assert_eq!(json["name"], "web-app.1");
        assert_eq!(json["service_id"], "svc-abc");
        assert_eq!(json["node_id"], "node-xyz");
        assert_eq!(json["slot"], 1);
        assert_eq!(json["desired_state"], "running");
        assert_eq!(json["state"], "running");
        assert_eq!(json["status_message"], "started");
        assert_eq!(json["error"], serde_json::Value::Null);
        assert_eq!(json["container_id"], "container-123");
        assert_eq!(json["container_pid"], 100);
        assert_eq!(json["container_exit_code"], 0);
        assert_eq!(json["version"], 3);
    }

    #[test]
    fn test_task_detail_serialize_failed() {
        let t = TaskDetail {
            id: "task-failed".into(),
            name: None,
            service_id: Some("svc-abc".into()),
            node_id: Some("node-1".into()),
            slot: None,
            desired_state: Some("shutdown".into()),
            state: Some("failed".into()),
            status_message: Some("task failed".into()),
            error: Some("exit code 1".into()),
            container_id: Some("dead-ctn".into()),
            container_pid: Some(0),
            container_exit_code: Some(1),
            labels: vec![],
            version: None,
            created_at: None,
            updated_at: None,
        };
        let json = serde_json::to_value(&t).expect("serialize");
        assert_eq!(json["state"], "failed");
        assert_eq!(json["error"], "exit code 1");
        assert_eq!(json["desired_state"], "shutdown");
        assert_eq!(json["container_exit_code"], 1);
    }

    #[test]
    fn test_task_detail_serialize_minimal() {
        let t = TaskDetail {
            id: "task-min".into(),
            name: None,
            service_id: None,
            node_id: None,
            slot: None,
            desired_state: None,
            state: None,
            status_message: None,
            error: None,
            container_id: None,
            container_pid: None,
            container_exit_code: None,
            labels: vec![],
            version: None,
            created_at: None,
            updated_at: None,
        };
        let json = serde_json::to_value(&t).expect("serialize");
        assert_eq!(json["name"], serde_json::Value::Null);
        assert_eq!(json["state"], serde_json::Value::Null);
        assert_eq!(json["labels"], serde_json::Value::Array(vec![]));
    }

    // ---- ListTasksQuery (Deserialize) ----

    #[test]
    fn test_list_tasks_query_deserialize_with_service() {
        let raw = r#"{"service":"web-app"}"#;
        let query: ListTasksQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.service.as_deref(), Some("web-app"));
        assert!(query.node.is_none());
        assert!(query.desired_state.is_none());
    }

    #[test]
    fn test_list_tasks_query_deserialize_with_all_filters() {
        let raw = r#"{"service":"web-app","node":"node-1","desired_state":"running"}"#;
        let query: ListTasksQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.service.as_deref(), Some("web-app"));
        assert_eq!(query.node.as_deref(), Some("node-1"));
        assert_eq!(query.desired_state.as_deref(), Some("running"));
    }

    #[test]
    fn test_list_tasks_query_deserialize_empty() {
        let raw = r#"{}"#;
        let query: ListTasksQuery = serde_json::from_str(raw).expect("deserialize");
        assert!(query.service.is_none());
        assert!(query.node.is_none());
        assert!(query.desired_state.is_none());
    }

    // ---- ServiceHealthResponse (Serialize) ----

    #[test]
    fn test_service_health_response_healthy() {
        let mut states = std::collections::HashMap::new();
        states.insert("running".to_string(), 3);
        states.insert("complete".to_string(), 1);

        let r = ServiceHealthResponse {
            service_name: "web-app".into(),
            healthy: true,
            message: None,
            running_tasks: 3,
            total_tasks: 4,
            task_states: states,
        };
        let json = serde_json::to_value(&r).expect("serialize");
        assert_eq!(json["service_name"], "web-app");
        assert_eq!(json["healthy"], true);
        assert_eq!(json["message"], serde_json::Value::Null);
        assert_eq!(json["running_tasks"], 3);
        assert_eq!(json["total_tasks"], 4);
        assert_eq!(json["task_states"]["running"], 3);
    }

    #[test]
    fn test_service_health_response_unhealthy() {
        let mut states = std::collections::HashMap::new();
        states.insert("failed".to_string(), 1);
        states.insert("shutdown".to_string(), 2);

        let r = ServiceHealthResponse {
            service_name: "api".into(),
            healthy: false,
            message: Some("No running tasks".into()),
            running_tasks: 0,
            total_tasks: 3,
            task_states: states,
        };
        let json = serde_json::to_value(&r).expect("serialize");
        assert_eq!(json["healthy"], false);
        assert_eq!(json["message"], "No running tasks");
        assert_eq!(json["running_tasks"], 0);
        assert_eq!(json["task_states"]["failed"], 1);
    }

    #[test]
    fn test_service_health_response_zero_replicas() {
        let r = ServiceHealthResponse {
            service_name: "stopped-app".into(),
            healthy: false,
            message: Some("Service has 0 replicas configured".into()),
            running_tasks: 0,
            total_tasks: 0,
            task_states: std::collections::HashMap::new(),
        };
        let json = serde_json::to_value(&r).expect("serialize");
        assert_eq!(json["healthy"], false);
        assert_eq!(json["total_tasks"], 0);
        assert_eq!(json["task_states"], serde_json::Value::Object(serde_json::Map::new()));
    }
}
