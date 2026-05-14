//! Compose management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::items_after_statements, clippy::double_ended_iterator_last)]
use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use garde::Validate;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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
pub async fn list_composes(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ComposeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::compose::Entity>(&state.db, params.page as u64, params.limit()).await?;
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
    let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
    compose_active.compose_status = Set(ApplicationStatus::Running);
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
    let docker = state.docker.clone();
    let deployment_id = deployment.deployment_id.clone();
    tokio::spawn(async move {
        let deploy_future = Box::pin(oxploy_jobs::deploy::run_compose_deploy(&db, &docker, job));
        match deploy_future.await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "compose deploy completed");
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
        tokio::process::Command::new("docker")
            .args(["stack", "rm", app_name])
            .output()
            .await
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
    active.compose_status = Set(if stop_success {
        ApplicationStatus::Idle
    } else {
        ApplicationStatus::Error
    });
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Start a compose service (re-deploy from stored compose file).
pub async fn start(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Starting a stopped compose is effectively a redeploy
    deploy(auth, State(state), Path(id)).await
}
