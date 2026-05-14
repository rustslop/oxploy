//! Application management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::items_after_statements, clippy::double_ended_iterator_last, clippy::cast_sign_loss)]

use axum::{extract::{Path, Query, State}, Json};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use garde::Validate;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

/// Response for application resources.
#[derive(Debug, Serialize)]
pub struct ApplicationResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub build_type: String,
    pub source_type: String,
    pub application_status: String,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::application::Model> for ApplicationResponse {
    fn from(m: oxploy_infra::db::entities::application::Model) -> Self {
        let repo_url = match (&m.owner, &m.repository) {
            (Some(owner), Some(repo)) => Some(format!("https://github.com/{owner}/{repo}")),
            _ => None,
        };
        Self {
            id: m.application_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            environment_id: m.environment_id,
            server_id: m.server_id,
            build_type: format!("{:?}", m.build_type).to_lowercase(),
            source_type: format!("{:?}", m.source_type).to_lowercase(),
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            repo_url,
            branch: m.branch,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List applications, optionally filtered by environment, with pagination.
pub async fn list_applications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ApplicationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::application::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<ApplicationResponse> = result.data.into_iter().map(ApplicationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating an application.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateApplicationRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub project_id: String,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub build_type: Option<String>,
    #[garde(skip)]
    pub source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
}

/// Create a new application.
pub async fn create_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    // Find the default environment for the project.
    let envs = oxploy_infra::db::services::core::find_environments_by_project(
        &state.db,
        &body.project_id,
    )
    .await?;
    let environment_id = envs
        .iter()
        .find(|e| e.is_default)
        .or_else(|| envs.first())
        .map(|e| e.environment_id.clone())
        .ok_or_else(|| {
            ApiError::Internal(format!(
                "no environment found for project {}",
                body.project_id
            ))
        })?;

    let app = oxploy_infra::db::services::core::create_application(
        &state.db,
        body.name.clone(),
        body.name, // app_name
        environment_id,
    )
    .await?;

    // Apply optional fields via update.
    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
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
        // Parse "owner/repo" from URL -- simplified: store as-is.
        active.repository = Set(repo_url.split('/').last().map(|s| s.to_string()));
    }

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Get an application by ID.
pub async fn get_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    Ok(Json(ApplicationResponse::from(app)))
}

/// Request body for updating an application.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateApplicationRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub build_type: Option<String>,
    #[garde(skip)]
    pub source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub env_vars: Option<serde_json::Value>,
}

/// Update an application by ID.
pub async fn update_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if let Some(server_id) = body.server_id {
        active.server_id = Set(Some(server_id));
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(ref source_type) = body.source_type {
        use oxploy_infra::db::entities::enums::SourceType;
        active.source_type = Set(match source_type.as_str() {
            "github" => SourceType::Github,
            "gitlab" => SourceType::Gitlab,
            "bitbucket" => SourceType::Bitbucket,
            "gitea" => SourceType::Gitea,
            "docker" => SourceType::Docker,
            other => {
                tracing::warn!(source_type = other, "unknown source type, defaulting to git");
                SourceType::Git
            }
        });
    }
    if let Some(ref build_type) = body.build_type {
        use oxploy_infra::db::entities::enums::BuildType;
        active.build_type = Set(match build_type.as_str() {
            "dockerfile" => BuildType::Dockerfile,
            "static" => BuildType::Static,
            "railpack" => BuildType::Railpack,
            "heroku_buildpacks" => BuildType::HerokuBuildpacks,
            "paketo_buildpacks" => BuildType::PaketoBuildpacks,
            other => {
                tracing::debug!(build_type = other, "defaulting build type to nixpacks");
                BuildType::Nixpacks
            }
        });
    }
    if let Some(ref repo_url) = body.repo_url {
        active.repository = Set(Some(repo_url.clone()));
    }
    if let Some(env_vars) = body.env_vars {
        active.env = Set(Some(env_vars.to_string()));
    }

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Delete an application by ID.
pub async fn delete_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::core::delete_application(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy an application (spawn a background deploy job).
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("deploy-{}", app.app_name),
        format!("/var/lib/oxploy/deployments/{id}/log"),
        Some(id.clone()),
        None,
    )
    .await?;

    // Update app status to running
    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut app_active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    app_active.application_status = Set(ApplicationStatus::Running);
    oxploy_infra::db::services::core::update_application(&state.db, app_active).await?;

    // Build the deploy job from the application model
    let mut job = oxploy_jobs::job::DeployJob {
        deployment_id: deployment.deployment_id.clone(),
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: format!("{:?}", app.source_type).to_lowercase(),
        docker_image: app.docker_image.clone(),
        registry_url: app.registry_url.clone(),
        registry_id: app.registry_id.clone(),
        repository: app.repository.clone(),
        owner: app.owner.clone(),
        branch: app.branch.clone(),
        build_path: app.build_path.clone(),
        dockerfile: app.dockerfile.clone(),
        docker_build_stage: app.docker_build_stage.clone(),
        build_args: app.build_args.clone(),
        build_secrets: app.build_secrets.clone(),
        command: app.command.clone(),
        args: app.args.as_ref().map(|v| v.to_string()),
        replicas: app.replicas,
        enable_submodules: app.enable_submodules,
        clean_cache: app.clean_cache,
        app_name: app.app_name.clone(),
        server_id: app.server_id.clone(),
        internal_port: None,
        is_preview: false,
        preview_deployment_id: None,
        log_path: deployment.log_path.clone(),
        ssh_key_path: None,
        git_token: None,
        gitea_url: None, // resolved below
    };

    // Resolve Gitea URL from the linked Gitea provider if applicable.
    if job.source_type == "gitea" {
        if let Some(ref gitea_id) = app.gitea_id {
            use sea_orm::EntityTrait;
            if let Ok(Some(gitea)) = oxploy_infra::db::entities::gitea::Entity::find_by_id(gitea_id)
                .one(&state.db)
                .await
            {
                job.gitea_url = Some(gitea.gitea_url);
            }
        }
    }

    // Spawn the deploy in the background
    let db = state.db.clone();
    let docker = state.docker.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name = app.app_name.clone();
    tokio::spawn(async move {
        event_bus.broadcast(format!(
            "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
        )).await;

        let deploy_future = Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
        match deploy_future.await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "deploy completed");
                event_bus.broadcast(format!(
                    "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
                )).await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = %e, "deploy failed");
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
                event_bus.broadcast(format!(
                    "{{\"type\":\"deploy_error\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\",\"error\":\"{e}\"}}"
                )).await;
            }
        }
    });

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Stop an application (scale Swarm service to 0 replicas).
pub async fn stop(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    // Scale Swarm service to 0
    let service_name = &existing.app_name;
    if state.docker.inspect_service(service_name).await.is_ok() {
        state
            .docker
            .scale_service(service_name, 0)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to stop service: {e}")))?;
    }

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.application_status = Set(ApplicationStatus::Idle);
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Start an application (scale Swarm service back to configured replicas).
pub async fn start(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    // Scale Swarm service back to configured replicas
    let service_name = &existing.app_name;
    if state.docker.inspect_service(service_name).await.is_ok() {
        state
            .docker
            .scale_service(service_name, existing.replicas.max(1) as u64)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to start service: {e}")))?;
    }

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.application_status = Set(ApplicationStatus::Running);
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Redeploy an application (trigger a new deploy).
pub async fn redeploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Redeploy is the same as deploy — creates a new deployment and runs the pipeline.
    deploy(auth, State(state), Path(id)).await
}

/// Reload an application (force restart the Swarm service).
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let service_name = &app.app_name;
    if state.docker.inspect_service(service_name).await.is_ok() {
        // Force a rolling restart by scaling to 0 then back to replicas
        state
            .docker
            .scale_service(service_name, 0)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to reload service: {e}")))?;
        state
            .docker
            .scale_service(service_name, app.replicas.max(1) as u64)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to restart service: {e}")))?;
    }

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env_vars: serde_json::Value,
}

/// Save environment variables for an application.
pub async fn save_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.env = Set(Some(body.env_vars.to_string()));
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}
