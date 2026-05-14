//! Docker Swarm service management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::extract::{Query, State};
use axum::Json;
use serde::Serialize;
use oxploy_domain::permissions::{Action, ResourceType};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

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
            let replicas = mode
                .and_then(|m| m.replicated.as_ref())
                .and_then(|r| r.replicas);

            let desired_replicas = replicas;

            let update_status = svc.update_status.as_ref().map(|u| {
                let state_str = u.state
                    .map_or_else(|| "unknown".to_string(), |s| format!("{s:?}").to_lowercase());
                format!(
                    "{state_str} (started: {})",
                    u.started_at.as_ref().map_or_else(|| "unknown".to_string(), |d| d.to_string()),
                )
            });

            SwarmServiceSummary {
                id: svc.id.unwrap_or_default(),
                name: spec
                    .and_then(|s| s.name.clone())
                    .unwrap_or_default(),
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
            let hostname = description
                .and_then(|d| d.hostname.clone());

            let status = node.status.as_ref()
                .and_then(|s| s.state)
                .map(|s| format!("{s:?}").to_lowercase());

            let role = node.spec.as_ref()
                .and_then(|s| s.role)
                .map(|r| format!("{r:?}").to_lowercase());

            let availability = node.spec.as_ref()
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
pub async fn deploy_swarm_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeploySwarmRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    use bollard::models::{ServiceSpec, TaskSpec, ServiceSpecMode, ServiceSpecModeReplicated};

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
            replicated: Some(ServiceSpecModeReplicated {
                replicas: Some(1),
            }),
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
