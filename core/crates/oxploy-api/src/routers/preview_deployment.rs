//! Preview deployment endpoints (PR-based preview environments).

#![allow(missing_docs)]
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
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for preview deployment resources.
#[derive(Debug, Serialize)]
pub struct PreviewDeploymentResponse {
    pub id: String,
    pub branch: String,
    pub pull_request_id: String,
    pub pull_request_number: String,
    pub pull_request_url: String,
    pub pull_request_title: String,
    pub app_name: String,
    pub application_id: String,
    pub status: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::preview_deployment::Model> for PreviewDeploymentResponse {
    fn from(m: oxploy_infra::db::entities::preview_deployment::Model) -> Self {
        Self {
            id: m.preview_deployment_id,
            branch: m.branch,
            pull_request_id: m.pull_request_id,
            pull_request_number: m.pull_request_number,
            pull_request_url: m.pull_request_url,
            pull_request_title: m.pull_request_title,
            app_name: m.app_name,
            application_id: m.application_id,
            status: format!("{:?}", m.preview_status).to_lowercase(),
            created_at: m.created_at,
        }
    }
}

/// List preview deployments by application ID.
#[instrument(skip_all)]
pub async fn list_preview_deployments(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PreviewDeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::preview_deployment::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<PreviewDeploymentResponse> =
        result.data.into_iter().map(PreviewDeploymentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a preview deployment.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreatePreviewDeploymentRequest {
    #[garde(length(min = 1, max = 255))]
    pub branch: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_id: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_number: String,
    #[garde(length(min = 1, max = 1000))]
    pub pull_request_url: String,
    #[garde(length(max = 255))]
    pub pull_request_title: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_comment_id: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new preview deployment.
#[instrument(skip_all)]
pub async fn create_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePreviewDeploymentRequest>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    body.validate()?;
    let preview = oxploy_infra::db::services::infra::create_preview_deployment(
        &state.db,
        body.branch,
        body.pull_request_id,
        body.pull_request_number,
        body.pull_request_url,
        body.pull_request_title,
        body.pull_request_comment_id,
        body.app_name,
        body.application_id,
    )
    .await?;

    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Get a preview deployment by ID.
#[instrument(skip_all)]
pub async fn get_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let preview = oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("preview deployment {id} not found")))?;
    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Delete a preview deployment by ID.
#[instrument(skip_all)]
pub async fn delete_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::PreviewDeployment)?;
    let res = oxploy_infra::db::services::infra::delete_preview_deployment(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("preview deployment {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Application-scoped preview deployment lifecycle endpoints
// ---------------------------------------------------------------------------

/// Request body for triggering a preview deploy from PR info.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct PreviewDeployRequest {
    /// The branch name being previewed.
    #[garde(length(min = 1, max = 255))]
    pub branch: String,
    /// The full commit SHA to deploy.
    #[garde(length(min = 1, max = 64))]
    pub commit_sha: String,
    /// The pull request number.
    #[garde(range(min = 1))]
    pub pull_request_number: u64,
    /// Whether to auto-destroy this preview when the PR closes.
    ///
    /// Defaults to `true` if omitted.
    #[serde(default = "default_auto_destroy")]
    #[garde(skip)]
    pub auto_destroy: bool,
}

fn default_auto_destroy() -> bool {
    true
}

/// Response returned after triggering a preview deployment.
#[derive(Debug, Serialize)]
pub struct PreviewDeployResponse {
    /// The queued job ID.
    pub job_id: String,
    /// The preview deployment ID.
    pub preview_id: String,
    /// The generated subdomain for the preview.
    pub subdomain: String,
    /// The lifecycle state of the preview.
    pub status: String,
}

/// `POST /applications/{id}/preview-deploy`
///
/// Creates a preview deployment for the given application from pull request
/// information. The subdomain is auto-generated and the deployment is queued.
#[instrument(skip_all)]
pub async fn preview_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(application_id): Path<String>,
    Json(body): Json<PreviewDeployRequest>,
) -> Result<(axum::http::StatusCode, Json<PreviewDeployResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;

    body.validate()?;

    // The request names the commit to build: the clone is pinned to it.
    let pinned_commit_sha = crate::routers::application::validated_commit_sha(&body.commit_sha)?;

    // Verify the parent application exists.
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;

    // Check that preview deployments are enabled for this application.
    if app.is_preview_deployments_active != Some(true) {
        return Err(ApiError::BadRequest(
            "preview deployments are not enabled for this application".to_string(),
        ));
    }

    // Generate the preview subdomain using the domain logic.
    let subdomain =
        oxploy_domain::preview::generate_preview_subdomain(&app.app_name, body.pull_request_number);

    // The preview record, its deployment record and the job are written in one
    // transaction: a job the queue refuses leaves neither record behind
    // (JOB-022).
    use sea_orm::TransactionTrait;
    let tx = state.db.begin().await?;
    let preview = oxploy_infra::db::services::infra::create_preview_deployment(
        &tx,
        body.branch.clone(),
        body.pull_request_number.to_string(),
        body.pull_request_number.to_string(),
        format!(
            "https://github.com/{}/pull/{}",
            app.owner.as_deref().unwrap_or(""),
            body.pull_request_number
        ),
        String::new(),
        String::new(),
        subdomain.clone(),
        application_id.clone(),
    )
    .await?;

    // Spawn the real preview deployment in the background: the PR branch is
    // cloned, built with the application's build pipeline, and served as the
    // `oxploy-{subdomain}` Swarm service behind a preview Traefik router
    // (apps-builds task 2 — this route used to serve a bare nginx:alpine
    // image before that landed).
    let preview_id = preview.preview_deployment_id.clone();
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("preview-deploy-{subdomain}"),
        format!("{}/deployments/{preview_id}/log", state.config.data_dir.trim_end_matches('/')),
        Some(application_id.clone()),
        None,
    )
    .await?;

    let job = oxploy_jobs::job::DeployJob {
        deployment_id: deployment.deployment_id.clone(),
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: format!("{:?}", app.source_type).to_lowercase(),
        docker_image: app.docker_image.clone(),
        registry_url: app.registry_url.clone(),
        registry_id: app
            .build_registry_id
            .clone()
            .filter(|id| !id.is_empty())
            .or_else(|| app.registry_id.clone()),
        repository: app.repository.clone(),
        owner: app.owner.clone(),
        // Build the PR branch, not the default branch.
        branch: Some(body.branch.clone()),
        build_path: app.build_path.clone(),
        dockerfile: app.dockerfile.clone(),
        docker_build_stage: app.docker_build_stage.clone(),
        // Preview-specific build inputs (build_secrets rehydrated by worker from DB).
        build_args: app.preview_build_args.clone().or_else(|| app.build_args.clone()),
        build_secrets: None,
        command: app.command.clone(),
        args: app.args.as_ref().map(|v| v.to_string()),
        replicas: 1,
        enable_submodules: app.enable_submodules,
        clean_cache: app.clean_cache,
        git_lfs_enabled: app.git_lfs_enabled,
        git_shallow_clone_enabled: app.git_shallow_clone_enabled,
        git_commit_sha: pinned_commit_sha.clone(),
        // The preview subdomain is the service app_name.
        app_name: subdomain.clone(),
        server_id: app.server_id.clone(),
        network_id: None,
        group_log_path: None,
        internal_port: app.preview_port,
        is_preview: true,
        preview_deployment_id: Some(preview.preview_deployment_id.clone()),
        log_path: deployment.log_path,
        ssh_key_path: None, // resolved from custom_git_ssh_key_id by the job
        git_token: None,
        gitea_url: None,
        data_dir: state.config.data_dir.clone(),
        rollback_id: None,
    };

    // A preview supersedes the earlier deployments of that same preview
    // only, and before the new job is queued (JOB-008).
    oxploy_jobs::cancel::supersede(
        &tx,
        &app.application_id,
        Some(&preview.preview_deployment_id),
        app.cancel_superseded,
    )
    .await?;
    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::Deploy,
        &job,
        job.server_id.as_deref(),
        crate::routers::actor_of(&auth),
    )
    .map_err(ApiError::from)?;
    let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(PreviewDeployResponse {
            job_id: queued.id,
            preview_id: preview.preview_deployment_id,
            subdomain,
            status: oxploy_domain::preview::PreviewLifecycle::Deploying.to_string(),
        }),
    ))
}

/// `DELETE /applications/{id}/preview-deploy/{preview_id}`
///
/// Destroys a preview deployment, removing the ephemeral environment,
/// Traefik config, and cleaning up the deployment record.
#[instrument(skip_all)]
pub async fn destroy_preview_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((application_id, preview_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::PreviewDeployment)?;

    // Verify the parent application exists.
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;

    // Verify the preview deployment exists and belongs to this application.
    let preview =
        oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &preview_id)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("preview deployment {preview_id} not found"))
            })?;

    if preview.application_id != application_id {
        return Err(ApiError::NotFound(format!(
            "preview deployment {preview_id} does not belong to application {application_id}"
        )));
    }

    // Teardown: remove the preview Swarm service (real preview deploys),
    // plus any legacy preview container, and the preview Traefik config on the
    // owning server.
    let service_name = oxploy_infra::docker::swarm_service_name(&preview.app_name);
    let container_name =
        format!("{}-preview-{}", app.app_name, &preview_id[..8.min(preview_id.len())]);
    let preview_config = std::path::Path::new(&state.config.data_dir)
        .join("traefik")
        .join("dynamic")
        .join(format!("{}.yml", preview.app_name));
    match state.resolve_server(app.server_id.as_deref()).await {
        Ok(ctx) => {
            let _ = ctx.docker().remove_service(&service_name).await;
            let _ = ctx.docker().stop_container(&container_name, Some(5)).await;
            let _ = ctx.docker().remove_container(&container_name, true).await;
            let _ = ctx.remove_file_if_exists(&preview_config).await;
            ctx.close().await;
        }
        Err(e) => {
            tracing::warn!(
                preview_id = %preview_id,
                server_id = ?app.server_id,
                error = %e,
                "failed to resolve server during preview deployment teardown (continuing)"
            );
        }
    }

    // Delete the preview deployment record.
    oxploy_infra::db::services::infra::delete_preview_deployment(&state.db, &preview_id).await?;

    Ok(Json(serde_json::json!({"ok": true, "preview_id": preview_id})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preview_deploy_request_deserialize() {
        let json =
            r#"{"branch": "feature-x", "commit_sha": "abc123def456", "pull_request_number": 42}"#;
        let req: PreviewDeployRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.branch, "feature-x");
        assert_eq!(req.commit_sha, "abc123def456");
        assert_eq!(req.pull_request_number, 42);
        assert!(req.auto_destroy);
    }

    #[test]
    fn test_preview_deploy_request_no_auto_destroy() {
        let json = r#"{"branch": "main", "commit_sha": "deadbeef", "pull_request_number": 1, "auto_destroy": false}"#;
        let req: PreviewDeployRequest = serde_json::from_str(json).unwrap();
        assert!(!req.auto_destroy);
    }

    #[test]
    fn test_preview_deploy_response_serialization() {
        let resp = PreviewDeployResponse {
            job_id: "job-1".into(),
            preview_id: "preview-123".to_string(),
            subdomain: "pr-42-myapp".to_string(),
            status: "created".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["preview_id"], "preview-123");
        assert_eq!(json["subdomain"], "pr-42-myapp");
        assert_eq!(json["status"], "created");
    }
}
