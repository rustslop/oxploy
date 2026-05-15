//! Application management endpoints.

#![allow(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::items_after_statements,
    clippy::double_ended_iterator_last,
    clippy::cast_sign_loss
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
use oxploy_infra::db::entities::enums::{ApplicationStatus, BuildType, SourceType};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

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
#[instrument(skip_all)]
pub async fn list_applications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ApplicationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::application::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ApplicationResponse> =
        result.data.into_iter().map(ApplicationResponse::from).collect();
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
#[instrument(skip_all)]
pub async fn create_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    // Find the default environment for the project.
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
            if let Ok(Some(gitea)) =
                oxploy_infra::db::entities::gitea::Entity::find_by_id(gitea_id).one(&state.db).await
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

        let deploy_future =
            Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
pub async fn redeploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Redeploy is the same as deploy — creates a new deployment and runs the pipeline.
    deploy(auth, State(state), Path(id)).await
}

/// Reload an application (force restart the Swarm service).
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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

// ---------------------------------------------------------------------------
// Group A: Provider Save Endpoints
// ---------------------------------------------------------------------------

/// Request body for saving build type configuration.
#[derive(Debug, Deserialize)]
pub struct SaveBuildTypeRequest {
    pub build_type: String,
    pub dockerfile: Option<String>,
    pub publish_directory: Option<String>,
    pub docker_context_path: Option<String>,
    pub docker_build_stage: Option<String>,
    pub heroku_version: Option<String>,
    pub is_static_spa: Option<bool>,
    pub railpack_version: Option<String>,
}

/// Save build type configuration for an application.
#[instrument(skip_all)]
pub async fn save_build_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveBuildTypeRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.build_type = Set(match body.build_type.as_str() {
        "dockerfile" => BuildType::Dockerfile,
        "nixpacks" => BuildType::Nixpacks,
        "static" => BuildType::Static,
        "railpack" => BuildType::Railpack,
        "heroku_buildpacks" => BuildType::HerokuBuildpacks,
        "paketo_buildpacks" => BuildType::PaketoBuildpacks,
        _ => BuildType::Nixpacks,
    });
    if let Some(v) = body.dockerfile {
        active.dockerfile = Set(Some(v));
    }
    if let Some(v) = body.publish_directory {
        active.publish_directory = Set(Some(v));
    }
    if let Some(v) = body.docker_context_path {
        active.docker_context_path = Set(Some(v));
    }
    if let Some(v) = body.docker_build_stage {
        active.docker_build_stage = Set(Some(v));
    }
    if let Some(v) = body.heroku_version {
        active.heroku_version = Set(Some(v));
    }
    if let Some(v) = body.is_static_spa {
        active.is_static_spa = Set(Some(v));
    }
    if let Some(v) = body.railpack_version {
        active.railpack_version = Set(Some(v));
    }

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving GitHub provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveGithubProviderRequest {
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub owner: Option<String>,
    pub build_path: Option<String>,
    pub github_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub trigger_type: Option<String>,
    pub enable_submodules: Option<bool>,
}

/// Save GitHub provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_github_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGithubProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Github);
    active.repository = Set(body.repository);
    active.branch = Set(body.branch);
    active.owner = Set(body.owner);
    active.build_path = Set(body.build_path);
    active.github_id = Set(body.github_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving GitLab provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveGitlabProviderRequest {
    pub gitlab_repository: Option<String>,
    pub gitlab_owner: Option<String>,
    pub gitlab_branch: Option<String>,
    pub gitlab_build_path: Option<String>,
    pub gitlab_id: Option<String>,
    pub gitlab_project_id: Option<i32>,
    pub gitlab_path_namespace: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
}

/// Save GitLab provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_gitlab_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGitlabProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Gitlab);
    active.gitlab_repository = Set(body.gitlab_repository);
    active.gitlab_owner = Set(body.gitlab_owner);
    active.gitlab_branch = Set(body.gitlab_branch);
    active.gitlab_build_path = Set(body.gitlab_build_path);
    active.gitlab_id = Set(body.gitlab_id);
    active.gitlab_project_id = Set(body.gitlab_project_id);
    active.gitlab_path_namespace = Set(body.gitlab_path_namespace);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving Bitbucket provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveBitbucketProviderRequest {
    pub bitbucket_repository: Option<String>,
    pub bitbucket_repository_slug: Option<String>,
    pub bitbucket_owner: Option<String>,
    pub bitbucket_branch: Option<String>,
    pub bitbucket_build_path: Option<String>,
    pub bitbucket_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
}

/// Save Bitbucket provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_bitbucket_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveBitbucketProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Bitbucket);
    active.bitbucket_repository = Set(body.bitbucket_repository);
    active.bitbucket_repository_slug = Set(body.bitbucket_repository_slug);
    active.bitbucket_owner = Set(body.bitbucket_owner);
    active.bitbucket_branch = Set(body.bitbucket_branch);
    active.bitbucket_build_path = Set(body.bitbucket_build_path);
    active.bitbucket_id = Set(body.bitbucket_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving Gitea provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveGiteaProviderRequest {
    pub gitea_repository: Option<String>,
    pub gitea_owner: Option<String>,
    pub gitea_branch: Option<String>,
    pub gitea_build_path: Option<String>,
    pub gitea_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
}

/// Save Gitea provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_gitea_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGiteaProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Gitea);
    active.gitea_repository = Set(body.gitea_repository);
    active.gitea_owner = Set(body.gitea_owner);
    active.gitea_branch = Set(body.gitea_branch);
    active.gitea_build_path = Set(body.gitea_build_path);
    active.gitea_id = Set(body.gitea_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving Docker provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveDockerProviderRequest {
    pub docker_image: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub registry_url: Option<String>,
}

/// Save Docker provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_docker_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveDockerProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Docker);
    active.docker_image = Set(body.docker_image);
    active.username = Set(body.username);
    active.password = Set(body.password);
    active.registry_url = Set(body.registry_url);
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Request body for saving raw Git provider configuration.
#[derive(Debug, Deserialize)]
pub struct SaveGitProviderRequest {
    pub custom_git_url: Option<String>,
    pub custom_git_branch: Option<String>,
    pub custom_git_build_path: Option<String>,
    pub custom_git_ssh_key_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
}

/// Save raw Git provider configuration for an application.
#[instrument(skip_all)]
pub async fn save_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGitProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Git);
    active.custom_git_url = Set(body.custom_git_url);
    active.custom_git_branch = Set(body.custom_git_branch);
    active.custom_git_build_path = Set(body.custom_git_build_path);
    active.custom_git_ssh_key_id = Set(body.custom_git_ssh_key_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Disconnect git provider — reset all provider fields to defaults.
#[instrument(skip_all)]
pub async fn disconnect_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.repository = Set(None);
    active.branch = Set(None);
    active.owner = Set(None);
    active.build_path = Set(Some("/".into()));
    active.github_id = Set(None);
    active.source_type = Set(SourceType::Github);
    active.application_status = Set(ApplicationStatus::Idle);
    active.watch_paths = Set(None);
    active.enable_submodules = Set(false);
    active.gitlab_repository = Set(None);
    active.gitlab_owner = Set(None);
    active.gitlab_branch = Set(None);
    active.gitlab_build_path = Set(None);
    active.gitlab_id = Set(None);
    active.gitlab_project_id = Set(None);
    active.gitlab_path_namespace = Set(None);
    active.bitbucket_repository = Set(None);
    active.bitbucket_repository_slug = Set(None);
    active.bitbucket_owner = Set(None);
    active.bitbucket_branch = Set(None);
    active.bitbucket_build_path = Set(None);
    active.bitbucket_id = Set(None);
    active.gitea_repository = Set(None);
    active.gitea_owner = Set(None);
    active.gitea_branch = Set(None);
    active.gitea_build_path = Set(None);
    active.gitea_id = Set(None);
    active.custom_git_url = Set(None);
    active.custom_git_branch = Set(None);
    active.custom_git_build_path = Set(None);
    active.custom_git_ssh_key_id = Set(None);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

// ---------------------------------------------------------------------------
// Group B: Deploy Lifecycle
// ---------------------------------------------------------------------------

/// Mark an application as running (manual status override).
#[instrument(skip_all)]
pub async fn mark_running(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    oxploy_infra::db::services::core::update_application_status(
        &state.db,
        &id,
        ApplicationStatus::Running,
    )
    .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Cancel the active deployment for an application.
#[instrument(skip_all)]
pub async fn cancel_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    oxploy_infra::db::services::core::update_application_status(
        &state.db,
        &id,
        ApplicationStatus::Idle,
    )
    .await?;

    let deployments =
        oxploy_infra::db::services::core::find_deployments_by_application(&state.db, &id).await?;

    if let Some(latest) = deployments.into_iter().find(|d| {
        d.status.as_ref().map_or(false, |s| {
            matches!(s, oxploy_infra::db::entities::enums::DeploymentStatus::Running)
        })
    }) {
        oxploy_infra::db::services::core::update_deployment_status(
            &state.db,
            &latest.deployment_id,
            oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled,
        )
        .await?;
    }

    let service_name = &app.app_name;
    if state.docker.inspect_service(service_name).await.is_ok() {
        let _ = state.docker.scale_service(service_name, 0).await;
    }

    Ok(Json(serde_json::json!({
        "success": true,
        "message": "Deployment cancellation requested"
    })))
}

/// Clean deployment queues for an application.
#[instrument(skip_all)]
pub async fn clean_queues(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let deployments =
        oxploy_infra::db::services::core::find_deployments_by_application(&state.db, &id).await?;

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

/// Clear old deployments for an application, keeping only the most recent.
#[instrument(skip_all)]
pub async fn clear_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let deleted = oxploy_infra::db::services::core::clear_old_deployments(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true, "deleted": deleted})))
}

/// Kill the active build container for an application.
#[instrument(skip_all)]
pub async fn kill_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;
    let build_prefix = format!("oxploy-build-{}", app.app_name);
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
// Group C: Config & Monitoring
// ---------------------------------------------------------------------------

/// Refresh the application's webhook deploy token.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.refresh_token = Set(Some(ulid::Ulid::new().to_string()));

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Read the Traefik dynamic config for an application.
#[instrument(skip_all)]
pub async fn read_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let config_dir =
        std::path::PathBuf::from(&state.config.data_dir).join("traefik").join("dynamic");
    let writer = oxploy_traefik::writer::ConfigWriter::new(config_dir);

    let config = writer
        .load_or_create_config(&app.app_name)
        .map_err(|e| ApiError::Internal(format!("failed to read traefik config: {e}")))?;

    Ok(Json(serde_json::to_value(&config).unwrap_or_default()))
}

/// Request body for updating Traefik config.
#[derive(Debug, Deserialize)]
pub struct UpdateTraefikConfigRequest {
    pub traefik_config: String,
}

/// Update the Traefik dynamic config for an application.
#[instrument(skip_all)]
pub async fn update_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let config_dir =
        std::path::PathBuf::from(&state.config.data_dir).join("traefik").join("dynamic");
    let writer = oxploy_traefik::writer::ConfigWriter::new(config_dir);

    writer
        .write_app_config_raw(&app.app_name, &body.traefik_config)
        .map_err(|e| ApiError::Internal(format!("failed to write traefik config: {e}")))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read monitoring stats for an application.
#[instrument(skip_all)]
pub async fn read_app_monitoring(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let store = oxploy_monitoring::storage::SampleStore::new(
        std::path::PathBuf::from(&state.config.data_dir).join("monitoring"),
    );
    let samples = store.load(&app.app_name);

    Ok(Json(serde_json::to_value(&samples).unwrap_or(serde_json::json!([]))))
}

/// Drop-deployment: set source to Docker and trigger deploy.
///
/// Used to deploy a pre-built Docker image without source code.
/// Updates the application source type to Docker, optionally sets a drop build path,
/// then triggers a normal deployment.
#[instrument(skip_all)]
pub async fn drop_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DropDeploymentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    active.source_type = Set(SourceType::Docker);
    if let Some(ref path) = body.drop_build_path {
        active.drop_build_path = Set(Some(path.clone()));
    }
    let app = oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    // Create a deployment record and spawn the deploy job
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("drop-deploy-{}", app.app_name),
        format!("/var/lib/oxploy/deployments/{id}/log"),
        Some(id.clone()),
        None,
    )
    .await?;

    let job = oxploy_jobs::job::DeployJob {
        deployment_id: deployment.deployment_id.clone(),
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: "docker".to_string(),
        docker_image: app.docker_image.clone(),
        registry_url: app.registry_url.clone(),
        registry_id: app.registry_id.clone(),
        repository: None,
        owner: None,
        branch: None,
        build_path: None,
        dockerfile: None,
        docker_build_stage: None,
        build_args: None,
        build_secrets: None,
        command: app.command.clone(),
        args: app.args.as_ref().map(|v| v.to_string()),
        replicas: app.replicas,
        enable_submodules: false,
        clean_cache: None,
        app_name: app.app_name.clone(),
        server_id: app.server_id.clone(),
        internal_port: None,
        is_preview: false,
        preview_deployment_id: None,
        log_path: deployment.log_path.clone(),
        ssh_key_path: None,
        git_token: None,
        gitea_url: None,
    };

    let db = state.db.clone();
    let docker = state.docker.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name = app.app_name.clone();
    tokio::spawn(async move {
        event_bus.broadcast(format!(
            "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
        )).await;

        match Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job)).await {
            Ok(_result) => {
                tracing::info!(deployment_id = %deployment_id, "drop deploy completed");
                event_bus.broadcast(format!(
                    "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
                )).await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = %e, "drop deploy failed");
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                ).await;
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

/// Request body for drop deployment.
#[derive(Debug, Deserialize)]
pub struct DropDeploymentRequest {
    pub drop_build_path: Option<String>,
}

// ---------------------------------------------------------------------------
// Group D: Search & Utility
// ---------------------------------------------------------------------------

/// Query parameters for application search.
#[derive(Debug, Deserialize)]
pub struct SearchApplicationsParams {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub environment_id: Option<String>,
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_per_page")]
    pub per_page: i64,
}

fn default_page() -> i64 {
    0
}
fn default_per_page() -> i64 {
    20
}

/// Search applications by query string.
#[instrument(skip_all)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchApplicationsParams>,
) -> Result<Json<PaginatedResponse<ApplicationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let query = params.q.as_deref().unwrap_or("");
    let page = params.page.max(0) as u64;
    let per_page = params.per_page.clamp(1, 100) as u64;

    if query.is_empty() {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::application::Entity,
        >(&state.db, page, per_page)
        .await?;
        let items: Vec<ApplicationResponse> =
            result.data.into_iter().map(ApplicationResponse::from).collect();
        let pagination =
            PaginationParams { page: (page + 1) as usize, per_page: per_page as usize };
        return Ok(Json(PaginatedResponse::new(items, &pagination, result.total as usize)));
    }

    let (items, total) = oxploy_infra::db::services::core::search_applications(
        &state.db,
        query,
        params.project_id.as_deref(),
        params.environment_id.as_deref(),
        page,
        per_page,
    )
    .await?;

    let responses: Vec<ApplicationResponse> =
        items.into_iter().map(ApplicationResponse::from).collect();
    let pagination = PaginationParams { page: (page + 1) as usize, per_page: per_page as usize };
    Ok(Json(PaginatedResponse::new(responses, &pagination, total as usize)))
}

/// Query parameters for reading application logs.
#[derive(Debug, Deserialize)]
pub struct ReadLogsParams {
    #[serde(default = "default_tail")]
    pub tail: u64,
    pub since: Option<String>,
    pub search: Option<String>,
}

fn default_tail() -> u64 {
    100
}

/// Read container logs for an application.
///
/// Supports `tail` (number of lines), `since` (UNIX timestamp), and `search` (substring filter).
#[instrument(skip_all)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ReadLogsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;

    let matching: Vec<_> = containers
        .into_iter()
        .filter(|c| c.names.as_ref().unwrap_or(&vec![]).iter().any(|n| n.contains(&app.app_name)))
        .collect();

    if matching.is_empty() {
        return Ok(Json(serde_json::json!({"logs": "", "containerId": null})));
    }

    let container_id = matching[0].id.clone().unwrap_or_default();

    // Parse `since` as UNIX timestamp (accepts integer seconds or RFC3339)
    let since = params.since.as_deref().and_then(|s| {
        s.parse::<i64>().ok().or_else(|| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|dt| dt.timestamp())
                .ok()
        })
    });

    let log_stream = state.docker.container_logs(&container_id, params.tail, since);

    use futures::StreamExt;
    let mut logs: Vec<String> = log_stream
        .filter_map(|item| async move {
            match item {
                Ok(log_output) => Some(log_output.to_string()),
                Err(_) => None,
            }
        })
        .take(1000)
        .collect()
        .await;

    // Apply search filter if provided
    if let Some(ref search) = params.search {
        if !search.is_empty() {
            let search_lower = search.to_lowercase();
            logs.retain(|line| line.to_lowercase().contains(&search_lower));
        }
    }

    let log_text = logs.join("");
    Ok(Json(serde_json::json!({
        "logs": log_text,
        "containerId": container_id
    })))
}

/// Request body for moving an application to a different environment.
#[derive(Debug, Deserialize)]
pub struct MoveApplicationRequest {
    pub target_environment_id: String,
}

/// Move an application to a different environment.
#[instrument(skip_all)]
pub async fn move_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}
