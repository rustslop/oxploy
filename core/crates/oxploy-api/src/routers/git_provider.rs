//! Git provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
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

/// Response for git provider resources.
#[derive(Debug, Serialize)]
pub struct GitProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub organization_id: String,
    pub user_id: String,
    pub shared_with_organization: bool,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::git_provider::Model> for GitProviderResponse {
    fn from(m: oxploy_infra::db::entities::git_provider::Model) -> Self {
        Self {
            id: m.git_provider_id,
            name: m.name,
            provider_type: format!("{:?}", m.provider_type).to_lowercase(),
            organization_id: m.organization_id,
            user_id: m.user_id,
            shared_with_organization: m.shared_with_organization,
            created_at: m.created_at,
        }
    }
}

/// List git providers by organization ID.
#[instrument(skip_all)]
pub async fn list_git_providers(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GitProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::git_provider::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<GitProviderResponse> =
        result.data.into_iter().map(GitProviderResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a git provider.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateGitProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub provider_type: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
    #[garde(length(min = 1))]
    pub user_id: String,
}

/// Create a new git provider.
#[instrument(skip_all)]
pub async fn create_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGitProviderRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::GitProviderType;

    let provider_type = match body.provider_type.as_str() {
        "gitlab" => GitProviderType::Gitlab,
        "bitbucket" => GitProviderType::Bitbucket,
        "gitea" => GitProviderType::Gitea,
        _ => GitProviderType::Github,
    };

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name,
        provider_type,
        body.organization_id,
        body.user_id,
    )
    .await?;

    Ok(Json(GitProviderResponse::from(provider)))
}

/// Request body for updating a git provider (all fields optional;
/// absent fields keep their stored values).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateGitProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(min = 1))]
    pub provider_type: Option<String>,
    #[garde(skip)]
    pub shared_with_organization: Option<bool>,
}

/// Update a git provider (DIV-13: the FE edit dialog needs a PATCH surface
/// — previously only create/delete existed, so an incorrect name or type
/// required delete + recreate).
#[instrument(skip_all)]
pub async fn update_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateGitProviderRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::GitProviderType;

    let existing = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))?;

    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = sea_orm::Set(name);
    }
    if let Some(ref provider_type) = body.provider_type {
        active.provider_type = sea_orm::Set(match provider_type.as_str() {
            "github" => GitProviderType::Github,
            "gitlab" => GitProviderType::Gitlab,
            "bitbucket" => GitProviderType::Bitbucket,
            "gitea" => GitProviderType::Gitea,
            other => {
                return Err(ApiError::Validation {
                    fields: [("provider_type".to_owned(), vec![format!(
                        "unknown provider_type '{other}' (accepted: github, gitlab, bitbucket, gitea)"
                    )])]
                    .into(),
                });
            }
        });
    }
    if let Some(shared) = body.shared_with_organization {
        active.shared_with_organization = sea_orm::Set(shared);
    }

    use sea_orm::ActiveModelTrait;
    let updated = active.update(&state.db).await?;
    Ok(Json(GitProviderResponse::from(updated)))
}

/// Get a git provider by ID.
#[instrument(skip_all)]
pub async fn get_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))?;
    Ok(Json(GitProviderResponse::from(provider)))
}

/// Delete a git provider by ID.
#[instrument(skip_all)]
pub async fn delete_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::GitProvider)?;
    let res = oxploy_infra::db::services::infra::delete_git_provider(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("git provider {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Shared webhook plumbing (notifications-git tasks 2–3)
// ---------------------------------------------------------------------------

/// Find applications matching a pushed repository/branch and spawn background
/// deploys for each, honoring watch paths
/// (`oxploy_domain::watch_paths::should_deploy_json`, notifications-git task 3).
///
/// Shared by all four git webhook receivers. Returns the app names deployed.
pub(crate) async fn spawn_matching_deploys(
    state: &AppState,
    provider_label: &str,
    owner: &str,
    repo: &str,
    branch: &str,
    changed_files: &[String],
) -> Result<Vec<String>, ApiError> {
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
                && app.branch.as_deref() == Some(branch)
        })
        .collect();
    spawn_deploys_for_apps(state, provider_label, matching, changed_files).await
}

/// Variant for events that carry no branch (e.g. GitHub `registry_package`):
/// deploys every **docker-source** application watching the repository
/// regardless of branch. A GHCR package push only updates a pre-built image,
/// so git-source applications on the same repository must NOT redeploy
/// (judge notifications-git round 12, LOW finding — filter now matches the
/// documented contract).
pub(crate) async fn spawn_matching_deploys_any_branch(
    state: &AppState,
    provider_label: &str,
    owner: &str,
    repo: &str,
) -> Result<Vec<String>, ApiError> {
    use oxploy_infra::db::entities::enums::SourceType;
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            matches!(app.source_type, SourceType::Docker)
                && app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
        })
        .collect();
    spawn_deploys_for_apps(state, provider_label, matching, &[]).await
}

/// Whether unsigned webhooks are explicitly re-enabled via the
/// `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true` opt-in (decider round 6 stopgap
/// ruling: webhook receivers fail closed when no provider secret is
/// configurable; this env var restores the legacy warn-and-accept behavior).
pub(crate) fn webhook_unsigned_allowed() -> bool {
    let enabled = std::env::var("OXPLOY_WEBHOOK_ALLOW_UNSIGNED")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if enabled {
        tracing::warn!(
            "OXPLOY_WEBHOOK_ALLOW_UNSIGNED is active — unsigned git webhooks are accepted \
             (fail-closed stopgap disabled; configure provider webhook secrets to restore \
             verification)"
        );
    }
    enabled
}

/// 503 error for webhook receivers with no configurable secret
/// (gitlab/gitea/bitbucket — no secret columns yet, defer #13).
pub(crate) fn webhook_unsigned_rejected(provider: &str) -> ApiError {
    ApiError::Unavailable(format!(
        "{provider} webhook verification is not configured: no webhook secret is set for this \
         provider (a future migration adds per-provider secret columns). Set \
         OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true to explicitly accept unsigned webhooks."
    ))
}

/// Spawn deploys for the given applications with watch-path gating.
async fn spawn_deploys_for_apps(
    state: &AppState,
    provider_label: &str,
    matching: Vec<oxploy_infra::db::entities::application::Model>,
    changed_files: &[String],
) -> Result<Vec<String>, ApiError> {
    let mut triggered = Vec::new();
    for app in matching {
        // Watch-path gating: a push that touches no watched path is skipped.
        if !oxploy_domain::watch_paths::should_deploy_json(&app.watch_paths, changed_files) {
            tracing::info!(
                application_id = %app.application_id,
                "webhook push skipped: no changed file matches watch paths"
            );
            continue;
        }

        let app_name = app.app_name.clone();
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("{provider_label} push to {}", app.branch.as_deref().unwrap_or("default")),
            format!("{}/logs/{}/deploy.log", state.config.data_dir, app_name),
            Some(app.application_id.clone()),
            None,
        )
        .await?;

        let build_type: oxploy_domain::types::BuildType = app.build_type.into();
        let job = oxploy_jobs::job::DeployJob {
            deployment_id: deployment.deployment_id.clone(),
            application_id: app.application_id.clone(),
            environment_id: app.environment_id.clone(),
            build_type,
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
            internal_port: None, // re-resolved from the ports table by the job
            is_preview: false,
            preview_deployment_id: None,
            log_path: deployment.log_path.clone(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            data_dir: state.config.data_dir.clone(),
        };

        let db = state.db.clone();
        let docker = state.docker.clone();
        let event_bus = state.event_bus.clone();
        let dep_id = deployment.deployment_id.clone();
        let evt_app_name = app_name.clone();
        tokio::spawn(async move {
            event_bus
                .broadcast(
                    serde_json::json!({
                        "type": "deploy_start",
                        "deploymentId": dep_id,
                        "app": evt_app_name,
                    })
                    .to_string(),
                )
                .await;
            let deploy_future =
                Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
            match deploy_future.await {
                Ok(_) => {
                    tracing::info!(deployment_id = %dep_id, "webhook deploy completed");
                    event_bus
                        .broadcast(
                            serde_json::json!({
                                "type": "deploy_done",
                                "deploymentId": dep_id,
                                "app": evt_app_name,
                            })
                            .to_string(),
                        )
                        .await;
                }
                Err(e) => {
                    tracing::error!(deployment_id = %dep_id, error = %e, "webhook deploy failed");
                    if let Err(status_err) =
                        oxploy_infra::db::services::core::update_deployment_status(
                            &db,
                            &dep_id,
                            oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                        )
                        .await
                    {
                        tracing::error!(
                            deployment_id = %dep_id,
                            error = %status_err,
                            "failed to mark deployment as Error"
                        );
                    }
                    event_bus
                        .broadcast(
                            serde_json::json!({
                                "type": "deploy_error",
                                "deploymentId": dep_id,
                                "app": evt_app_name,
                                "error": e.to_string(),
                            })
                            .to_string(),
                        )
                        .await;
                }
            }
        });

        triggered.push(app_name);
    }

    Ok(triggered)
}

/// Spawn a preview deployment for a pull-request webhook
/// (notifications-git task 6).
///
/// Mirrors the authed `preview_deploy` flow: creates the preview record +
/// deployment and builds the PR branch as the generated preview subdomain.
/// Only fires for applications with preview deployments enabled.
// Webhook fan-out context; grouping the params would churn all callers.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn spawn_matching_previews(
    state: &AppState,
    owner: &str,
    repo: &str,
    base_branch: &str,
    pr_number: u64,
    pr_branch: &str,
    pr_title: &str,
    pr_url: &str,
) -> Result<Vec<String>, ApiError> {
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            app.is_preview_deployments_active == Some(true)
                && app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
                && app.branch.as_deref() == Some(base_branch)
        })
        .collect();

    let mut triggered = Vec::new();
    for app in matching {
        let subdomain =
            oxploy_domain::preview::generate_preview_subdomain(&app.app_name, pr_number);

        let preview = oxploy_infra::db::services::infra::create_preview_deployment(
            &state.db,
            pr_branch.to_owned(),
            pr_number.to_string(),
            pr_number.to_string(),
            pr_url.to_owned(),
            String::new(),
            pr_title.to_owned(),
            subdomain.clone(),
            app.application_id.clone(),
        )
        .await?;

        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("preview-deploy-{subdomain}"),
            format!(
                "{}/deployments/{}/log",
                preview.preview_deployment_id,
                state.config.data_dir.trim_end_matches('/')
            ),
            Some(app.application_id.clone()),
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
            registry_id: app.registry_id.clone(),
            repository: app.repository.clone(),
            owner: app.owner.clone(),
            branch: Some(pr_branch.to_owned()),
            build_path: app.build_path.clone(),
            dockerfile: app.dockerfile.clone(),
            docker_build_stage: app.docker_build_stage.clone(),
            build_args: app.preview_build_args.clone().or_else(|| app.build_args.clone()),
            build_secrets: app.preview_build_secrets.clone().or_else(|| app.build_secrets.clone()),
            command: app.command.clone(),
            args: app.args.as_ref().map(|v| v.to_string()),
            replicas: 1,
            enable_submodules: app.enable_submodules,
            clean_cache: app.clean_cache,
            app_name: subdomain.clone(),
            server_id: app.server_id.clone(),
            internal_port: app.preview_port,
            is_preview: true,
            preview_deployment_id: Some(preview.preview_deployment_id.clone()),
            log_path: deployment.log_path.clone(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            data_dir: state.config.data_dir.clone(),
        };

        let db = state.db.clone();
        let docker = state.docker.clone();
        let preview_id = preview.preview_deployment_id.clone();
        let preview_subdomain = subdomain.clone();
        tokio::spawn(async move {
            match Box::pin(oxploy_jobs::deploy::run_preview_deploy(&db, &docker, job)).await {
                Ok(result) => {
                    tracing::info!(
                        preview_id = %preview_id,
                        image = %result.image,
                        "PR webhook preview deploy completed"
                    );
                }
                Err(e) => {
                    tracing::error!(preview_id = %preview_id, error = %e, "PR webhook preview deploy failed");
                }
            }
        });

        triggered.push(preview_subdomain);
    }

    Ok(triggered)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- GitProviderResponse (Serialize) ----

    #[test]
    fn test_git_provider_response_serialize_full() {
        let resp = GitProviderResponse {
            id: "gp-123".into(),
            name: "my-github".into(),
            provider_type: "github".into(),
            organization_id: "org-abc".into(),
            user_id: "user-xyz".into(),
            shared_with_organization: true,
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "gp-123");
        assert_eq!(json["name"], "my-github");
        assert_eq!(json["provider_type"], "github");
        assert_eq!(json["organization_id"], "org-abc");
        assert_eq!(json["user_id"], "user-xyz");
        assert_eq!(json["shared_with_organization"], true);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_git_provider_response_serialize_not_shared() {
        let resp = GitProviderResponse {
            id: "gp-456".into(),
            name: "personal-gitlab".into(),
            provider_type: "gitlab".into(),
            organization_id: "org-abc".into(),
            user_id: "user-1".into(),
            shared_with_organization: false,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["shared_with_organization"], false);
        assert_eq!(json["provider_type"], "gitlab");
    }

    // ---- CreateGitProviderRequest (Deserialize + Validate) ----

    #[test]
    fn test_create_git_provider_request_deserialize_valid() {
        let raw = r#"{"name":"my-github","provider_type":"github","organization_id":"org-1","user_id":"user-1"}"#;
        let req: CreateGitProviderRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "my-github");
        assert_eq!(req.provider_type, "github");
        assert_eq!(req.organization_id, "org-1");
        assert_eq!(req.user_id, "user-1");
    }

    #[test]
    fn test_create_git_provider_request_deserialize_all_types() {
        for provider in &["github", "gitlab", "bitbucket", "gitea", "custom"] {
            let raw = format!(
                r#"{{"name":"p-{provider}","provider_type":"{provider}","organization_id":"o","user_id":"u"}}"#
            );
            let req: CreateGitProviderRequest = serde_json::from_str(&raw).expect("deserialize");
            assert_eq!(req.provider_type, *provider);
        }
    }

    #[test]
    fn test_create_git_provider_request_validate_valid() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: "user-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_git_provider_request_validate_empty_name() {
        let req = CreateGitProviderRequest {
            name: String::new(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: "user-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_validate_name_too_long() {
        let req = CreateGitProviderRequest {
            name: "a".repeat(101).into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: "user-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_validate_empty_provider_type() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: String::new(),
            organization_id: "org-1".into(),
            user_id: "user-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_validate_empty_user_id() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: String::new(),
        };
        assert!(req.validate().is_err());
    }
}
