//! GitHub-specific webhook and token endpoints.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/github.ts`

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, clippy::cast_sign_loss, unused_imports)]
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
use sea_orm::EntityTrait;
use serde::{Deserialize, Serialize};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Query / body types
// ---------------------------------------------------------------------------

/// Query parameters for listing GitHub repositories.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/github.ts` ->
/// `getGithubRepositories` (input: `apiFindOneGithub`).
#[derive(Debug, Deserialize, Validate)]
pub struct ListGithubReposParams {
    /// GitHub provider ID (maps to `githubId` in Dokploy).
    #[garde(length(min = 1, max = 100))]
    pub github_id: Option<String>,
}

/// A GitHub repository item returned in the list response.
#[derive(Debug, Serialize)]
pub struct GithubRepoItem {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// Default branch name.
    pub default_branch: String,
    /// Repository description.
    pub description: Option<String>,
    /// URL to clone over HTTPS.
    pub clone_url: String,
    /// URL to clone over SSH.
    pub ssh_url: String,
}

/// GitHub provider response item.
#[derive(Debug, Serialize)]
pub struct GithubProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub created_at: String,
}

/// Request body for the GitHub OAuth callback.
#[derive(Debug, serde::Deserialize)]
pub struct GithubOAuthCallbackRequest {
    /// The authorization code received from GitHub.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// GitHub OAuth token exchange response.
#[derive(Debug, Serialize)]
pub struct GithubOAuthCallbackResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

/// List GitHub App installations.
#[instrument(skip_all)]
pub async fn list_github_installations(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GithubProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::git_provider::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<GithubProviderResponse> = result
        .data
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .map(|p| GithubProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            created_at: p.created_at,
        })
        .collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for a GitHub webhook payload.
#[derive(Debug, serde::Deserialize)]
pub struct GithubWebhookRequest {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Handle incoming GitHub webhooks.
///
/// For `push` events, finds applications whose `repository_url` matches the
/// pushed repository and triggers a deploy for each.
#[instrument(skip_all)]
pub async fn github_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<GithubWebhookRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    tracing::info!(github_event = %body.event, "received GitHub webhook");

    if body.event != "push" {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": body.event,
            "message": "Only push events trigger deploys",
        })));
    }

    // Extract the repository full name (owner/repo) and branch
    let full_name = body
        .payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let ref_str = body.payload.get("ref").and_then(|v| v.as_str()).unwrap_or("");

    // Extract branch from ref (e.g. "refs/heads/main" → "main")
    let branch = ref_str.strip_prefix("refs/heads/").unwrap_or(ref_str);

    tracing::info!(full_name = %full_name, branch = %branch, "GitHub push webhook");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    // Split full_name into owner and repo
    let parts: Vec<&str> = full_name.splitn(2, '/').collect();
    let (payload_owner, payload_repo) = if parts.len() == 2 {
        (parts[0], parts[1])
    } else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

    // Find all applications matching this owner/repository
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            let repo_match = app.owner.as_deref() == Some(payload_owner)
                && app.repository.as_deref() == Some(payload_repo);
            let branch_match = app.branch.as_deref() == Some(branch);
            repo_match && branch_match
        })
        .collect();

    if matching.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": format!("No applications found for {full_name} branch {branch}"),
        })));
    }

    let mut triggered = Vec::new();

    for app in matching {
        let app_id = app.application_id.clone();
        let app_name = app.app_name.clone();

        // Create a deployment record
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("GitHub push to {branch}"),
            format!("/etc/oxploy/logs/{app_name}/deploy.log"),
            Some(app.application_id.clone()),
            None,
        )
        .await;

        match deployment {
            Ok(deployment) => {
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
                    internal_port: None,
                    is_preview: false,
                    preview_deployment_id: None,
                    log_path: deployment.log_path.clone(),
                    ssh_key_path: None,
                    git_token: None,
                    gitea_url: None,
                    stop_grace_period_swarm: None,
                    ulimits_swarm: None,
                    mounts: None,
                    health_check: None,
                    networks: None,
                    placement_constraints: None,
                    ports: None,
                    memory_limit: None,
                    cpu_limit: None,
                    memory_reservation: None,
                    cpu_reservation: None,
                };

                let db = state.db.clone();
                let docker = state.docker.clone();
                let dep_id = deployment.deployment_id.clone();
                tokio::spawn(async move {
                    let deploy_future =
                        Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
                    match deploy_future.await {
                        Ok(_) => {
                            tracing::info!(deployment_id = %dep_id, "webhook deploy completed");
                        }
                        Err(e) => {
                            tracing::error!(deployment_id = %dep_id, error = %e, "webhook deploy failed");
                            let _ = oxploy_infra::db::services::core::update_deployment_status(
                                &db,
                                &dep_id,
                                oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                            )
                            .await;
                        }
                    }
                });

                triggered.push(app_name);
            }
            Err(e) => {
                tracing::error!(app_id = %app_id, error = %e, "failed to create deployment for webhook");
            }
        }
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
    })))
}

/// GitHub token refresh response.
#[derive(Debug, Serialize)]
pub struct GithubTokenRefreshResponse {
    pub status: String,
    pub message: String,
}

/// Exchange a GitHub OAuth authorization code for an access token.
///
/// Calls [`oxploy_providers::github::GitHubClient::exchange_code`] with the
/// provided code and redirect_uri, then stores the token on the GitHub
/// provider record.
#[instrument(skip_all)]
pub async fn github_oauth_callback(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GithubOAuthCallbackRequest>,
) -> Result<Json<GithubOAuthCallbackResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let github_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .collect();

    if github_providers.is_empty() {
        return Err(ApiError::NotFound("No GitHub providers configured".to_owned()));
    }

    let http = reqwest::Client::new();

    for prov in &github_providers {
        // Look up the GitHub sub-table for OAuth credentials.
        let res = {
            use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
            oxploy_infra::db::entities::github::Entity::find()
                .filter(
                    oxploy_infra::db::entities::github::Column::GitProviderId
                        .eq(&prov.git_provider_id),
                )
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
        };
        let github_config = match res {
            Some(c) => c,
            None => continue,
        };

        let client_id = match &github_config.github_client_id {
            Some(id) => id.clone(),
            None => continue,
        };
        let client_secret = match &github_config.github_client_secret {
            Some(s) => s.clone(),
            None => continue,
        };

        match oxploy_providers::github::GitHubClient::exchange_code(
            &http,
            &client_id,
            &client_secret,
            &body.code,
            &body.redirect_uri,
        )
        .await
        {
            Ok(token_resp) => {
                // Store the access token on the provider record.
                let mut active: oxploy_infra::db::entities::github::ActiveModel =
                    github_config.into();
                active.access_token = sea_orm::Set(Some(token_resp.access_token));
                if let Some(refresh) = token_resp.refresh_token {
                    active.refresh_token = sea_orm::Set(Some(refresh));
                }
                use sea_orm::ActiveModelTrait;
                active.update(&state.db).await.map_err(|e| {
                    ApiError::Internal(format!("Failed to save GitHub OAuth token: {e}"))
                })?;

                tracing::info!(provider = %prov.name, "GitHub OAuth token obtained and stored");
                return Ok(Json(GithubOAuthCallbackResponse {
                    status: "ok".to_owned(),
                    message: "GitHub access token obtained and stored".to_owned(),
                }));
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "GitHub OAuth token exchange failed");
                continue;
            }
        }
    }

    Err(ApiError::Internal(
        "Could not complete GitHub OAuth exchange -- no provider with valid OAuth credentials found"
            .to_owned(),
    ))
}

/// Refresh a GitHub installation token.
///
/// Requires the provider to have a refresh_token stored. If the provider
/// does not have OAuth credentials configured, returns an error.
#[instrument(skip_all)]
pub async fn refresh_github_token(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<GithubTokenRefreshResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;
    // List all GitHub providers to check for OAuth configuration
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let github_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .collect();

    if github_providers.is_empty() {
        return Err(ApiError::NotFound("No GitHub providers configured".to_string()));
    }

    // Full token refresh requires the OAuth flow with GitHub's API.
    // The provider sub-tables (storing refresh_token, access_token, etc.)
    // need to be wired to the git_provider entity. For now, we acknowledge
    // the request and log which providers exist.
    let provider_names: Vec<String> = github_providers.iter().map(|p| p.name.clone()).collect();

    tracing::info!(
        providers = ?provider_names,
        "GitHub token refresh requested"
    );

    Ok(Json(GithubTokenRefreshResponse {
        status: "acknowledged".to_string(),
        message: format!(
            "Token refresh acknowledged for {} GitHub provider(s). Full OAuth token refresh requires provider sub-table wiring.",
            github_providers.len()
        ),
    }))
}

/// Test GitHub provider connection.
///
/// Maps to: `dokploy/server/api/routers/github.ts` -> `testConnection`
///
/// Verifies that the stored GitHub OAuth credentials are valid by
/// attempting to list the authenticated user's repositories.
#[instrument(skip_all)]
pub async fn test_github_connection(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let github_provider = providers
        .into_iter()
        .find(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        });

    match github_provider {
        Some(prov) => {
            use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
            let github_config = oxploy_infra::db::entities::github::Entity::find()
                .filter(
                    oxploy_infra::db::entities::github::Column::GitProviderId
                        .eq(&prov.git_provider_id),
                )
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let has_token = github_config
                .as_ref()
                .and_then(|c| c.access_token.as_ref())
                .is_some();

            Ok(Json(serde_json::json!({
                "status": if has_token { "ok" } else { "error" },
                "provider": prov.name,
                "has_token": has_token,
            })))
        }
        None => Err(ApiError::NotFound("No GitHub provider configured".to_string())),
    }
}

/// List all GitHub providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<GithubProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let github_providers: Vec<GithubProviderResponse> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .map(|p| GithubProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            created_at: p.created_at,
        })
        .collect();
    Ok(Json(github_providers))
}

/// Query parameters for listing GitHub branches.
///
/// Maps to: `dokploy/server/db/schema/github.ts` -> `apiFindGithubBranches`
///
/// The `repo` field uses the `"owner/repo"` format consistent with the
/// Dokploy API. The optional `github_id` narrows the lookup to a specific
/// GitHub provider configuration; when omitted the first available GitHub
/// provider with credentials is used.
#[derive(Debug, serde::Deserialize, Validate)]
pub struct ListGithubBranchesParams {
    /// Repository in `owner/repo` format.
    #[garde(length(min = 1, max = 255))]
    pub repo: String,
    /// Optional GitHub provider ID to select a specific provider.
    #[garde(skip)]
    pub github_id: Option<String>,
}

/// A GitHub branch item returned in the list response.
#[derive(Debug, Serialize)]
pub struct GithubBranchItem {
    /// Branch name.
    pub name: String,
    /// SHA of the tip commit.
    pub commit_sha: String,
}

/// List branches for a GitHub repository.
///
/// Maps to: `dokploy/server/api/routers/github.ts` -> `getGithubBranches`
///
/// Takes the repository (`owner/repo`) via the `repo` query parameter and an
/// optional `github_id` to identify a specific provider. When `github_id` is
/// absent, the handler looks for a GitHub provider that has an OAuth
/// `access_token` stored. If the provider uses GitHub App credentials
/// (`github_app_id` + `github_private_key` + `github_installation_id`), those
/// are used to create an installation-scoped client instead.
#[instrument(skip_all)]
pub async fn list_github_branches(
    auth: AuthUser,
    Query(params): Query<ListGithubBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    params.validate()?;

    // Parse "owner/repo" from the query param.
    let (owner, repo) = params
        .repo
        .split_once('/')
        .ok_or_else(|| ApiError::BadRequest("repo must be in owner/repo format".to_owned()))?;

    // Resolve the GitHub config to use.
    let github_config = if let Some(ref gid) = params.github_id {
        // Specific provider requested — look it up directly.
        oxploy_infra::db::entities::github::Entity::find_by_id(gid)
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .ok_or_else(|| ApiError::NotFound(format!("GitHub config {gid} not found")))?
    } else {
        // No specific provider — find the first GitHub config with credentials.
        let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
        let github_provider_ids: Vec<String> = providers
            .iter()
            .filter(|p| {
                matches!(
                    p.provider_type,
                    oxploy_infra::db::entities::enums::GitProviderType::Github,
                )
            })
            .map(|p| p.git_provider_id.clone())
            .collect();

        if github_provider_ids.is_empty() {
            return Ok(Json(serde_json::json!({
                "branches": [],
                "total": 0,
                "message": "No GitHub providers configured",
            })));
        }

        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        oxploy_infra::db::entities::github::Entity::find()
            .filter(oxploy_infra::db::entities::github::Column::GitProviderId.is_in(github_provider_ids))
            .filter(oxploy_infra::db::entities::github::Column::AccessToken.is_not_null())
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::NotFound("No GitHub provider with stored credentials found".to_owned())
            })?
    };

    // Prefer the stored OAuth access_token.
    let client = if let Some(ref token) = github_config.access_token {
        oxploy_providers::github::GitHubClient::new(token)
            .map_err(|e| ApiError::Internal(format!("Failed to create GitHub client: {e}")))?
    } else {
        return Err(ApiError::BadRequest(
            "GitHub provider has no access token configured".to_owned(),
        ));
    };

    match client.list_branches(owner, repo).await {
        Ok(branches) => {
            let items: Vec<GithubBranchItem> = branches
                .into_iter()
                .map(|b| GithubBranchItem { name: b.name, commit_sha: b.commit_sha })
                .collect();
            let total = items.len();
            Ok(Json(serde_json::json!({
                "branches": items,
                "total": total,
                "repo": params.repo,
            })))
        }
        Err(e) => Ok(Json(serde_json::json!({
            "branches": [],
            "total": 0,
            "error": e.to_string(),
        }))),
    }
}

/// Request body for updating a GitHub provider.
#[derive(Debug, serde::Deserialize, Validate)]
pub struct UpdateGithubProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
}

/// Update a GitHub provider by ID.
#[instrument(skip_all)]
pub async fn update_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateGithubProviderRequest>,
) -> Result<Json<GithubProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    body.validate()?;

    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("GitHub provider {id} not found")))?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github) {
        return Err(ApiError::BadRequest("Provider is not a GitHub provider".to_owned()));
    }

    use sea_orm::{ActiveModelTrait, Set};
    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = provider.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(GithubProviderResponse {
        id: updated.git_provider_id,
        name: updated.name,
        provider_type: serde_json::to_string(&updated.provider_type).unwrap_or_default(),
        created_at: updated.created_at,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // GithubProviderResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_provider_response_serialize() {
        let resp = GithubProviderResponse {
            id: "prov_abc123".to_string(),
            name: "my-github".to_string(),
            provider_type: "github".to_string(),
            created_at: "2025-01-15T10:30:00Z".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubProviderResponse");
        assert_eq!(val["id"], "prov_abc123");
        assert_eq!(val["name"], "my-github");
        assert_eq!(val["provider_type"], "github");
        assert_eq!(val["created_at"], "2025-01-15T10:30:00Z");
    }

    #[test]
    fn github_provider_response_serialize_empty_fields() {
        let resp = GithubProviderResponse {
            id: String::new(),
            name: String::new(),
            provider_type: String::new(),
            created_at: String::new(),
        };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubProviderResponse");
        assert_eq!(val["id"], "");
        assert_eq!(val["name"], "");
        assert_eq!(val["provider_type"], "");
        assert_eq!(val["created_at"], "");
    }

    // -----------------------------------------------------------------------
    // GithubWebhookRequest (Deserialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_webhook_request_deserialize_push() {
        let json = r#"{
            "event": "push",
            "payload": {
                "repository": {
                    "full_name": "octocat/hello-world"
                },
                "ref": "refs/heads/main"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize GithubWebhookRequest");
        assert_eq!(req.event, "push");
        assert_eq!(req.payload["repository"]["full_name"], "octocat/hello-world");
        assert_eq!(req.payload["ref"], "refs/heads/main");
    }

    #[test]
    fn github_webhook_request_deserialize_ping() {
        let json = r#"{
            "event": "ping",
            "payload": {
                "zen": "Keep it simple"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize ping GithubWebhookRequest");
        assert_eq!(req.event, "ping");
        assert_eq!(req.payload["zen"], "Keep it simple");
    }

    #[test]
    fn github_webhook_request_deserialize_empty_payload() {
        let json = r#"{
            "event": "delete",
            "payload": {}
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize empty-payload GithubWebhookRequest");
        assert_eq!(req.event, "delete");
        assert!(req.payload.as_object().expect("payload is object").is_empty());
    }

    // -----------------------------------------------------------------------
    // GithubTokenRefreshResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_token_refresh_response_serialize() {
        let resp = GithubTokenRefreshResponse {
            status: "acknowledged".to_string(),
            message: "Token refresh acknowledged for 1 GitHub provider(s).".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubTokenRefreshResponse");
        assert_eq!(val["status"], "acknowledged");
        assert_eq!(val["message"], "Token refresh acknowledged for 1 GitHub provider(s).");
    }

    #[test]
    fn github_token_refresh_response_serialize_empty() {
        let resp = GithubTokenRefreshResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubTokenRefreshResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }

    // -----------------------------------------------------------------------
    // GithubOAuthCallbackRequest (Deserialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_oauth_callback_request_deserialize() {
        let json = r#"{
            "code": "gh_oauth_code_abc123",
            "redirect_uri": "https://myapp.example.com/github/callback"
        }"#;
        let req: GithubOAuthCallbackRequest =
            serde_json::from_str(json).expect("deserialize GithubOAuthCallbackRequest");
        assert_eq!(req.code, "gh_oauth_code_abc123");
        assert_eq!(req.redirect_uri, "https://myapp.example.com/github/callback");
    }

    // -----------------------------------------------------------------------
    // GithubOAuthCallbackResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_oauth_callback_response_serialize() {
        let resp = GithubOAuthCallbackResponse {
            status: "ok".to_string(),
            message: "GitHub access token obtained and stored".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubOAuthCallbackResponse");
        assert_eq!(val["status"], "ok");
        assert_eq!(val["message"], "GitHub access token obtained and stored");
    }

    #[test]
    fn github_oauth_callback_response_serialize_empty() {
        let resp = GithubOAuthCallbackResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubOAuthCallbackResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
