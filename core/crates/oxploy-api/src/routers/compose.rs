//! Compose management endpoints.

#![allow(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::items_after_statements,
    clippy::double_ended_iterator_last
)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::ApplicationStatus;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for compose resources.
#[derive(Debug, Serialize)]
pub struct ComposeResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub compose_source_type: String,
    pub compose_status: String,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::compose::Model> for ComposeResponse {
    fn from(m: oxploy_infra::db::entities::compose::Model) -> Self {
        let repo_url = match (&m.owner, &m.repository) {
            (Some(owner), Some(repo)) => Some(format!("https://github.com/{owner}/{repo}")),
            _ => None,
        };
        Self {
            id: m.compose_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            environment_id: m.environment_id,
            server_id: m.server_id,
            compose_source_type: serde_json::to_string(&m.source_type).unwrap_or_default(),
            compose_status: serde_json::to_string(&m.compose_status).unwrap_or_default(),
            repo_url,
            branch: m.branch,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List compose services, optionally filtered by environment.
#[instrument(skip_all)]
pub async fn list_composes(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ComposeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::compose::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ComposeResponse> = result.data.into_iter().map(ComposeResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a compose service.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateComposeRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub project_id: String,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub compose_source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub compose_content: Option<String>,
}

/// Create a new compose service.
#[instrument(skip_all)]
pub async fn create_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;
    body.validate()?;
    let compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name, // app_name
        body.project_id,
        body.compose_content.unwrap_or_default(),
    )
    .await?;

    // Apply optional fields via update.
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if let Some(server_id) = body.server_id {
        active.server_id = Set(Some(server_id));
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(ref repo_url) = body.repo_url {
        active.repository = Set(repo_url.split('/').last().map(|s| s.to_string()));
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Get a compose service by ID.
#[instrument(skip_all)]
pub async fn get_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    Ok(Json(ComposeResponse::from(compose)))
}

/// Request body for updating a compose service.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateComposeRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub compose_content: Option<String>,
}

/// Update a compose service by ID.
#[instrument(skip_all)]
pub async fn update_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if let Some(server_id) = body.server_id {
        active.server_id = Set(Some(server_id));
    }
    if let Some(compose_content) = body.compose_content {
        active.compose_file = Set(compose_content);
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Delete a compose service by ID.
#[instrument(skip_all)]
pub async fn delete_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Compose)?;
    oxploy_infra::db::services::core::delete_compose(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a compose service (create a deployment record).
#[instrument(skip_all)]
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("compose-deploy-{}", compose.app_name),
        format!("/var/lib/oxploy/deployments/compose-{id}/log"),
        None,
        Some(id.clone()),
    )
    .await?;

    // Update compose status to running
    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
        compose.clone().into();
    compose_active.compose_status = Set(ApplicationStatus::Running);
    oxploy_infra::db::services::core::update_compose(&state.db, compose_active).await?;

    let compose_app_name = compose.app_name.clone();
    let job = oxploy_jobs::job::ComposeDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        compose_id: compose.compose_id.clone(),
        environment_id: compose.environment_id.clone(),
        app_name: compose.app_name.clone(),
        randomize: compose.randomize,
        suffix: compose.suffix.clone(),
        compose_type: format!("{:?}", compose.compose_type).to_lowercase(),
        isolated_deployment: compose.isolated_deployment,
        isolated_deployments_volume: compose.isolated_deployments_volume,
        server_id: compose.server_id.clone(),
        log_path: deployment.log_path.clone(),
    };

    let db = state.db.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name_for_events = compose_app_name.clone();
    tokio::spawn(async move {
        // Broadcast lifecycle events so WS clients stream compose deploys
        // (wiring-fixes task 7).
        event_bus
            .broadcast(format!(
                "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
            ))
            .await;
        let deploy_future = Box::pin(oxploy_jobs::deploy::run_compose_deploy(&db, job));
        match deploy_future.await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "compose deploy completed");
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
                    ))
                    .await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = %e, "compose deploy failed");
                if let Err(status_err) = oxploy_infra::db::services::core::update_deployment_status(
                    &db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                )
                .await
                {
                    tracing::error!(
                        deployment_id = %deployment_id,
                        error = %status_err,
                        "failed to mark deployment as Error — deployment may be stuck as Running"
                    );
                }
            }
        }
    });

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Stop a compose service (docker stack rm or docker compose down).
#[instrument(skip_all)]
pub async fn stop(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let app_name = &existing.app_name;
    let compose_type = format!("{:?}", existing.compose_type).to_lowercase();

    // Stop via docker CLI -- check the result and set status accordingly.
    let stop_result = if compose_type == "stack" {
        tokio::process::Command::new("docker").args(["stack", "rm", app_name]).output().await
    } else {
        tokio::process::Command::new("docker")
            .args(["compose", "-p", app_name, "down"])
            .output()
            .await
    };

    let stop_success = match stop_result {
        Ok(output) => output.status.success(),
        Err(e) => {
            tracing::error!(app_name = %app_name, error = %e, "failed to execute docker stop command");
            false
        }
    };

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status =
        Set(if stop_success { ApplicationStatus::Idle } else { ApplicationStatus::Error });
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Start a compose service (re-deploy from stored compose file).
#[instrument(skip_all)]
pub async fn start(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Starting a stopped compose is effectively a redeploy
    deploy(auth, State(state), Path(id)).await
}

// ---------------------------------------------------------------------------
// Deploy Lifecycle
// ---------------------------------------------------------------------------

/// Redeploy a compose service (same as deploy — creates new deployment).
#[instrument(skip_all)]
pub async fn redeploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    deploy(auth, State(state), Path(id)).await
}

/// Cancel the active deployment for a compose service.
#[instrument(skip_all)]
pub async fn cancel_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    // Set status back to idle
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
    active.compose_status = Set(ApplicationStatus::Idle);
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    // Cancel running deployments for this compose
    let deployments = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id.clone()))
        .all(&state.db)
        .await?;

    for d in deployments {
        if d.status.as_ref().map_or(false, |s| {
            matches!(s, oxploy_infra::db::entities::enums::DeploymentStatus::Running)
        }) {
            oxploy_infra::db::services::core::update_deployment_status(
                &state.db,
                &d.deployment_id,
                oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled,
            )
            .await?;
        }
    }

    // Stop via docker
    let app_name = &compose.app_name;
    let compose_type = format!("{:?}", compose.compose_type).to_lowercase();
    if compose_type == "stack" {
        let _ =
            tokio::process::Command::new("docker").args(["stack", "rm", app_name]).output().await;
    } else {
        let _ = tokio::process::Command::new("docker")
            .args(["compose", "-p", app_name, "down"])
            .output()
            .await;
    }

    Ok(Json(serde_json::json!({
        "success": true,
        "message": "Deployment cancellation requested"
    })))
}

/// Clean deployment queues for a compose service.
#[instrument(skip_all)]
pub async fn clean_queues(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    use sea_orm::EntityTrait;
    let deployments = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id.clone()))
        .all(&state.db)
        .await?;

    let mut cleaned = 0u64;
    for d in deployments {
        if d.status.as_ref().map_or(false, |s| {
            matches!(s, oxploy_infra::db::entities::enums::DeploymentStatus::Running)
        }) {
            oxploy_infra::db::services::core::update_deployment_status(
                &state.db,
                &d.deployment_id,
                oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled,
            )
            .await?;
            cleaned += 1;
        }
    }

    Ok(Json(serde_json::json!({"ok": true, "cleaned": cleaned})))
}

/// Clear old deployments for a compose service, keeping only the most recent.
#[instrument(skip_all)]
pub async fn clear_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    use sea_orm::EntityTrait;
    let all = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id.clone()))
        .order_by_desc(oxploy_infra::db::entities::deployment::Column::CreatedAt)
        .all(&state.db)
        .await?;

    if all.len() <= 1 {
        return Ok(Json(serde_json::json!({"ok": true, "deleted": 0})));
    }

    let keep_id = &all[0].deployment_id;
    let mut deleted = 0u64;
    for d in &all[1..] {
        if d.deployment_id != *keep_id {
            oxploy_infra::db::entities::deployment::Entity::delete_by_id(d.deployment_id.clone())
                .exec(&state.db)
                .await?;
            deleted += 1;
        }
    }

    Ok(Json(serde_json::json!({"ok": true, "deleted": deleted})))
}

/// Kill the active build container for a compose service.
#[instrument(skip_all)]
pub async fn kill_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;
    let build_prefix = format!("oxploy-build-{}", compose.app_name);
    let mut killed = 0u64;
    for c in &containers {
        let names = c.names.as_ref().cloned().unwrap_or_default();
        if names.iter().any(|n| n.contains(&build_prefix)) {
            if let Some(cid) = c.id.as_deref() {
                if state.docker.stop_container(cid, Some(0)).await.is_ok() {
                    killed += 1;
                }
            }
        }
    }

    Ok(Json(serde_json::json!({"ok": true, "killed": killed})))
}

// ---------------------------------------------------------------------------
// Config & Utility
// ---------------------------------------------------------------------------

/// Refresh the compose service's deploy token (regenerates webhook deploy token).
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status = Set(ApplicationStatus::Idle);
    active.refresh_token = Set(Some(ulid::Ulid::new().to_string()));

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Disconnect git provider from a compose service.
#[instrument(skip_all)]
pub async fn disconnect_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.repository = Set(None);
    active.owner = Set(None);
    active.branch = Set(None);
    active.compose_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Query parameters for compose search.
#[derive(Debug, Deserialize)]
pub struct SearchComposesParams {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub environment_id: Option<String>,
    #[serde(default = "default_page")]
    pub page: usize,
    #[serde(default = "default_per_page")]
    pub per_page: usize,
}

fn default_page() -> usize {
    1
}
fn default_per_page() -> usize {
    20
}

/// Search compose services by query string and filters.
#[instrument(skip_all)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchComposesParams>,
) -> Result<Json<PaginatedResponse<ComposeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let per_page = params.per_page.clamp(1, 100);
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::compose::Entity,
    >(&state.db, params.page as u64, per_page as u64)
    .await?;

    let mut items: Vec<ComposeResponse> =
        result.data.into_iter().map(ComposeResponse::from).collect();

    // Server-side filtering by query string
    if let Some(ref q) = params.q {
        let q_lower = q.to_lowercase();
        items.retain(|c| {
            c.name.to_lowercase().contains(&q_lower)
                || c.app_name.to_lowercase().contains(&q_lower)
                || c.description
                    .as_deref()
                    .map(|d| d.to_lowercase().contains(&q_lower))
                    .unwrap_or(false)
        });
    }

    // Filter by project_id (via environment lookup would be needed; for now skip if not matching)
    if let Some(ref project_id) = params.project_id {
        let _ = project_id; // Environment→project resolution requires a join; filter is best-effort
    }

    // Filter by environment_id
    if let Some(ref env_id) = params.environment_id {
        items.retain(|c| c.environment_id == *env_id);
    }

    let pagination = PaginationParams { page: params.page, per_page };
    let total = items.len();
    Ok(Json(PaginatedResponse::new(items, &pagination, total)))
}

/// Read logs for a compose service.
#[instrument(skip_all)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;

    let matching: Vec<_> = containers
        .into_iter()
        .filter(|c| {
            c.names.as_ref().unwrap_or(&vec![]).iter().any(|n| n.contains(&compose.app_name))
        })
        .collect();

    if matching.is_empty() {
        return Ok(Json(serde_json::json!({"logs": "", "containerId": null})));
    }

    let container_id = matching[0].id.clone().unwrap_or_default();
    let log_stream = state.docker.container_logs(&container_id, 100, None);

    use futures::StreamExt;
    let logs: Vec<String> = log_stream
        .filter_map(|item| async move {
            match item {
                Ok(log_output) => Some(log_output.to_string()),
                Err(_) => None,
            }
        })
        .take(500)
        .collect()
        .await;

    Ok(Json(serde_json::json!({
        "logs": logs.join(""),
        "containerId": container_id
    })))
}

/// Request body for moving a compose service to a different environment.
#[derive(Debug, Deserialize)]
pub struct MoveComposeRequest {
    pub target_environment_id: String,
}

/// Move a compose service to a different environment.
#[instrument(skip_all)]
pub async fn move_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Load services defined in the compose file.
#[instrument(skip_all)]
pub async fn load_services(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let compose_content = &compose.compose_file;
    let parsed: Result<serde_yaml::Value, _> = serde_yaml::from_str(compose_content);
    let services =
        parsed.ok().and_then(|v| v.get("services").cloned()).unwrap_or(serde_yaml::Value::Null);

    Ok(Json(serde_json::to_value(&services).unwrap_or(serde_json::json!({}))))
}

/// Load mounts by service from the compose file.
#[instrument(skip_all)]
pub async fn load_mounts_by_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<LoadMountsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let compose_content = &compose.compose_file;
    let parsed: Result<serde_yaml::Value, _> = serde_yaml::from_str(compose_content);
    let mounts = parsed
        .ok()
        .and_then(|v| v.get("services")?.get(&params.service)?.get("volumes").cloned())
        .unwrap_or(serde_yaml::Value::Null);

    Ok(Json(serde_json::to_value(&mounts).unwrap_or(serde_json::json!([]))))
}

/// Query parameters for load mounts.
#[derive(Debug, Deserialize)]
pub struct LoadMountsParams {
    pub service: String,
}

/// Fetch the source type of a compose file.
#[instrument(skip_all)]
pub async fn fetch_source_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    Ok(Json(serde_json::json!({
        "sourceType": format!("{:?}", compose.source_type).to_lowercase()
    })))
}

/// Get the converted (randomized) compose content.
#[instrument(skip_all)]
pub async fn get_converted_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    // Apply randomization if suffix is present
    let content = if compose.randomize && !compose.suffix.is_empty() {
        match oxploy_domain::compose::root::randomize_compose_with_suffix(
            &compose.compose_file,
            &compose.suffix,
        ) {
            Ok(randomized) => randomized,
            Err(_) => compose.compose_file.clone(),
        }
    } else {
        compose.compose_file.clone()
    };

    Ok(Json(serde_json::json!({
        "composeFile": content
    })))
}

/// Update randomization settings for a compose service.
#[derive(Debug, Deserialize)]
pub struct UpdateRandomizeRequest {
    pub randomize: Option<bool>,
    pub suffix: Option<String>,
}

#[instrument(skip_all)]
pub async fn randomize_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRandomizeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(v) = body.randomize {
        active.randomize = Set(v);
    }
    if let Some(v) = body.suffix {
        active.suffix = Set(v);
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Update isolated deployment settings for a compose service.
#[derive(Debug, Deserialize)]
pub struct UpdateIsolatedRequest {
    pub isolated_deployment: Option<bool>,
    pub isolated_deployments_volume: Option<String>,
}

#[instrument(skip_all)]
pub async fn isolated_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateIsolatedRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(v) = body.isolated_deployment {
        active.isolated_deployment = Set(v);
    }
    if let Some(v) = body.isolated_deployments_volume {
        let _ = v; // Volume name not stored separately; field is bool
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::from(updated)))
}

/// Get the default command for a compose service.
#[instrument(skip_all)]
pub async fn get_default_command(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    Ok(Json(serde_json::json!({
        "command": format!("docker compose -p {} up -d", compose.app_name)
    })))
}

/// Save environment variables for a compose service.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env_vars: serde_json::Value,
}

#[instrument(skip_all)]
pub async fn save_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.env = Set(Some(body.env_vars.to_string()));
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Template Subsystem
// ---------------------------------------------------------------------------

/// List available templates (local catalog).
#[instrument(skip_all)]
pub async fn templates(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let templates_dir = std::path::PathBuf::from(&state.config.data_dir).join("templates");
    let mut templates = Vec::new();

    if templates_dir.exists() {
        let entries = std::fs::read_dir(&templates_dir)
            .map_err(|e| ApiError::Internal(format!("failed to read templates dir: {e}")))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map_or(false, |e| e == "json") {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Ok(meta) = serde_json::from_str::<serde_json::Value>(&content) {
                        templates.push(meta);
                    }
                }
            }
        }
    }

    Ok(Json(serde_json::json!({"templates": templates})))
}

/// Get tags for a template (placeholder for remote registry).
#[derive(Debug, Deserialize)]
pub struct GetTagsParams {
    pub template_id: Option<String>,
}

#[instrument(skip_all)]
pub async fn get_tags(
    auth: AuthUser,
    State(_state): State<AppState>,
    Query(params): Query<GetTagsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    // Tags would come from remote registry; return empty for now
    Ok(Json(serde_json::json!({
        "tags": [],
        "templateId": params.template_id
    })))
}

/// Process a template — resolve variables and return the result.
#[derive(Debug, Deserialize)]
pub struct ProcessTemplateRequest {
    pub metadata: serde_json::Value,
    pub variables: std::collections::HashMap<String, String>,
    pub server_ip: Option<String>,
    pub project_name: Option<String>,
}

#[instrument(skip_all)]
pub async fn process_template(
    auth: AuthUser,
    Json(body): Json<ProcessTemplateRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let schema = oxploy_templates::helpers::Schema {
        server_ip: body.server_ip.unwrap_or_else(|| "localhost".into()),
        project_name: body.project_name.unwrap_or_else(|| "default".into()),
    };

    let env = oxploy_templates::processors::TemplateEnv::Object(
        body.variables.into_iter().map(|(k, v)| (k, serde_json::Value::String(v))).collect(),
    );

    let template = oxploy_templates::processors::CompleteTemplate {
        metadata: body.metadata,
        variables: std::collections::HashMap::new(),
        config: oxploy_templates::processors::TemplateConfig {
            isolated: None,
            domains: vec![],
            env,
            mounts: None,
        },
    };

    let processed = oxploy_templates::processors::process_template(&template, &schema);

    Ok(Json(serde_json::json!({
        "envs": processed.envs,
        "domains": processed.domains.len(),
        "mounts": processed.mounts.len()
    })))
}

/// Preview a template — process and return the full compose content.
#[derive(Debug, Deserialize)]
pub struct PreviewTemplateRequest {
    pub compose_content: String,
    pub variables: std::collections::HashMap<String, String>,
    pub server_ip: Option<String>,
    pub project_name: Option<String>,
}

#[instrument(skip_all)]
pub async fn preview_template(
    auth: AuthUser,
    Json(body): Json<PreviewTemplateRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let schema = oxploy_templates::helpers::Schema {
        server_ip: body.server_ip.unwrap_or_else(|| "localhost".into()),
        project_name: body.project_name.unwrap_or_else(|| "default".into()),
    };

    // Process variables in the compose content
    let mut resolved = body.compose_content;
    for (key, value) in &body.variables {
        resolved = resolved.replace(&format!("${{{key}}}"), value);
    }
    // Also process built-in helpers
    resolved = oxploy_templates::helpers::process_value(&resolved, &body.variables, &schema);

    Ok(Json(serde_json::json!({
        "resolvedCompose": resolved
    })))
}

/// Deploy a template — create compose from template and deploy.
#[derive(Debug, Deserialize)]
pub struct DeployTemplateRequest {
    pub name: String,
    pub project_id: String,
    pub compose_content: String,
    pub variables: Option<std::collections::HashMap<String, String>>,
    pub server_ip: Option<String>,
}

#[instrument(skip_all)]
pub async fn deploy_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeployTemplateRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;

    // Resolve variables in the compose content
    let mut resolved = body.compose_content;
    if let Some(ref vars) = body.variables {
        let schema = oxploy_templates::helpers::Schema {
            server_ip: body.server_ip.unwrap_or_else(|| "localhost".into()),
            project_name: body.name.clone(),
        };
        for (key, value) in vars {
            resolved = resolved.replace(&format!("${{{key}}}"), value);
        }
        resolved = oxploy_templates::helpers::process_value(&resolved, vars, &schema);
    }

    // Find the default environment for the project
    let envs =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, &body.project_id)
            .await?;
    let environment_id = envs
        .iter()
        .find(|e| e.is_default)
        .or_else(|| envs.first())
        .map(|e| e.environment_id.clone())
        .ok_or_else(|| {
            ApiError::Internal(format!("no environment found for project {}", body.project_id))
        })?;

    let compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name,
        environment_id,
        resolved,
    )
    .await?;

    // Create deployment record and spawn the compose deploy job
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("template-deploy-{}", compose.app_name),
        format!("/var/lib/oxploy/deployments/compose-{}/log", compose.compose_id),
        None,
        Some(compose.compose_id.clone()),
    )
    .await?;

    // Update compose status to running
    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
        compose.clone().into();
    compose_active.compose_status = Set(ApplicationStatus::Running);
    let compose =
        oxploy_infra::db::services::core::update_compose(&state.db, compose_active).await?;

    let job = oxploy_jobs::job::ComposeDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        compose_id: compose.compose_id.clone(),
        environment_id: compose.environment_id.clone(),
        app_name: compose.app_name.clone(),
        randomize: compose.randomize,
        suffix: compose.suffix.clone(),
        compose_type: format!("{:?}", compose.compose_type).to_lowercase(),
        isolated_deployment: compose.isolated_deployment,
        isolated_deployments_volume: compose.isolated_deployments_volume,
        server_id: compose.server_id.clone(),
        log_path: deployment.log_path.clone(),
    };

    let db = state.db.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name_for_events = job.app_name.clone();
    tokio::spawn(async move {
        event_bus
            .broadcast(format!(
                "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
            ))
            .await;
        let deploy_future = Box::pin(oxploy_jobs::deploy::run_compose_deploy(&db, job));
        match deploy_future.await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "template compose deploy completed");
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
                    ))
                    .await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = %e, "template compose deploy failed");
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                )
                .await;
            }
        }
    });

    Ok(Json(serde_json::json!({
        "composeId": compose.compose_id,
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Import a compose service from external source.
#[derive(Debug, Deserialize)]
pub struct ImportComposeRequest {
    pub name: String,
    pub project_id: String,
    pub compose_content: String,
    pub source_url: Option<String>,
}

#[instrument(skip_all)]
pub async fn import_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ImportComposeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;

    let envs =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, &body.project_id)
            .await?;
    let environment_id = envs
        .iter()
        .find(|e| e.is_default)
        .or_else(|| envs.first())
        .map(|e| e.environment_id.clone())
        .ok_or_else(|| {
            ApiError::Internal(format!("no environment found for project {}", body.project_id))
        })?;

    let mut compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name,
        environment_id,
        body.compose_content,
    )
    .await?;

    // Set source URL if provided
    if let Some(ref url) = body.source_url {
        let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
        active.repository = Set(Some(url.clone()));
        compose = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    }

    // Create deployment record and spawn the compose deploy job
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("import-deploy-{}", compose.app_name),
        format!("/var/lib/oxploy/deployments/compose-{}/log", compose.compose_id),
        None,
        Some(compose.compose_id.clone()),
    )
    .await?;

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
        compose.clone().into();
    compose_active.compose_status = Set(ApplicationStatus::Running);
    let compose =
        oxploy_infra::db::services::core::update_compose(&state.db, compose_active).await?;

    let job = oxploy_jobs::job::ComposeDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        compose_id: compose.compose_id.clone(),
        environment_id: compose.environment_id.clone(),
        app_name: compose.app_name.clone(),
        randomize: compose.randomize,
        suffix: compose.suffix.clone(),
        compose_type: format!("{:?}", compose.compose_type).to_lowercase(),
        isolated_deployment: compose.isolated_deployment,
        isolated_deployments_volume: compose.isolated_deployments_volume,
        server_id: compose.server_id.clone(),
        log_path: deployment.log_path.clone(),
    };

    let db = state.db.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name_for_events = job.app_name.clone();
    tokio::spawn(async move {
        event_bus
            .broadcast(format!(
                "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
            ))
            .await;
        let deploy_future = Box::pin(oxploy_jobs::deploy::run_compose_deploy(&db, job));
        match deploy_future.await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "import compose deploy completed");
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name_for_events}\"}}"
                    ))
                    .await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = %e, "import compose deploy failed");
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                )
                .await;
            }
        }
    });

    Ok(Json(serde_json::json!({
        "composeId": compose.compose_id,
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn make_compose_model() -> oxploy_infra::db::entities::compose::Model {
        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, ComposeType, SourceTypeCompose,
        };
        oxploy_infra::db::entities::compose::Model {
            compose_id: "c_1".to_string(),
            name: "My Compose".to_string(),
            app_name: "my-compose".to_string(),
            description: Some("A test compose".to_string()),
            env: None,
            compose_file: "services:\n  web:\n    image: nginx".to_string(),
            refresh_token: None,
            source_type: SourceTypeCompose::Github,
            compose_type: ComposeType::DockerCompose,
            repository: Some("repo".to_string()),
            owner: Some("org".to_string()),
            branch: Some("main".to_string()),
            auto_deploy: None,
            gitlab_project_id: None,
            gitlab_repository: None,
            gitlab_owner: None,
            gitlab_branch: None,
            gitlab_path_namespace: None,
            bitbucket_repository: None,
            bitbucket_repository_slug: None,
            bitbucket_owner: None,
            bitbucket_branch: None,
            gitea_repository: None,
            gitea_owner: None,
            gitea_branch: None,
            custom_git_url: None,
            custom_git_branch: None,
            custom_git_ssh_key_id: None,
            command: String::new(),
            enable_submodules: false,
            compose_path: String::new(),
            suffix: String::new(),
            randomize: false,
            isolated_deployment: false,
            isolated_deployments_volume: false,
            trigger_type: None,
            compose_status: ApplicationStatus::Idle,
            environment_id: "env_1".to_string(),
            created_at: "2025-01-01".to_string(),
            updated_at: "2025-01-01".to_string(),
            watch_paths: None,
            github_id: None,
            gitlab_id: None,
            bitbucket_id: None,
            gitea_id: None,
            server_id: None,
            service_networks: None,
            icon: None,
            create_env_file: true,
        }
    }

    #[test]
    fn compose_response_from_model() {
        let model = make_compose_model();
        let resp = ComposeResponse::from(model);
        assert_eq!(resp.id, "c_1");
        assert_eq!(resp.name, "My Compose");
        assert_eq!(resp.app_name, "my-compose");
        assert_eq!(resp.environment_id, "env_1");
        assert!(resp.repo_url.is_some());
        assert_eq!(resp.branch.as_deref(), Some("main"));
    }

    #[test]
    fn compose_response_no_repo_url_without_owner_and_repo() {
        let mut model = make_compose_model();
        model.owner = None;
        model.repository = None;
        let resp = ComposeResponse::from(model);
        assert!(resp.repo_url.is_none());
    }

    #[test]
    fn deploy_template_request_deserialization() {
        let json = r#"{
            "name": "wordpress",
            "project_id": "proj_1",
            "compose_content": "services:\n  wp:\n    image: wordpress",
            "variables": {"DB_PASS": "secret123"},
            "server_ip": "192.168.1.1"
        }"#;
        let req: DeployTemplateRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "wordpress");
        assert_eq!(req.project_id, "proj_1");
        assert!(req.variables.is_some());
        assert!(req.server_ip.is_some());
    }

    #[test]
    fn deploy_template_request_minimal() {
        let json = r#"{
            "name": "test",
            "project_id": "proj_1",
            "compose_content": "services: {}"
        }"#;
        let req: DeployTemplateRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "test");
        assert!(req.variables.is_none());
        assert!(req.server_ip.is_none());
    }

    #[test]
    fn import_compose_request_deserialization() {
        let json = r#"{
            "name": "imported-app",
            "project_id": "proj_1",
            "compose_content": "services:\n  web:\n    image: nginx",
            "source_url": "https://github.com/org/compose"
        }"#;
        let req: ImportComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "imported-app");
        assert_eq!(req.source_url.as_deref(), Some("https://github.com/org/compose"));
    }

    #[test]
    fn update_compose_request_deserialization() {
        let json = r#"{"name": "updated-name"}"#;
        let req: UpdateComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name.as_deref(), Some("updated-name"));
    }

    #[test]
    fn update_isolated_request_deserialization() {
        let json = r#"{"isolated_deployment": true, "isolated_deployments_volume": "my-vol"}"#;
        let req: UpdateIsolatedRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.isolated_deployment, Some(true));
        assert_eq!(req.isolated_deployments_volume.as_deref(), Some("my-vol"));
    }

    #[test]
    fn search_composes_params_has_correct_fields() {
        let json = r#"{"q": "test", "environment_id": "env1", "page": 2, "per_page": 50}"#;
        let params: SearchComposesParams = serde_json::from_str(json).unwrap();
        assert_eq!(params.q.as_deref(), Some("test"));
        assert_eq!(params.environment_id.as_deref(), Some("env1"));
        assert_eq!(params.page, 2);
        assert_eq!(params.per_page, 50);
    }

    #[test]
    fn move_compose_request_deserialization() {
        let json = r#"{"target_environment_id": "env_2"}"#;
        let req: MoveComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "env_2");
    }
}
