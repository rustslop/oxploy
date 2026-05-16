//! Maps to: dokploy/routes/git-providers/gitlab.ts
//!
//! GitLab-specific workflow handlers: repository listing, branch listing,
//! OAuth token exchange, token refresh, and webhook receiver.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use garde::Validate;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Query / body types
// ---------------------------------------------------------------------------

/// Query parameters for listing GitLab repositories.
#[derive(Debug, Deserialize)]
pub struct ListGitlabReposParams {
    /// Page number (1-based).
    #[serde(default = "default_page")]
    pub page: i64,
    /// Items per page.
    #[serde(default = "default_per_page")]
    pub per_page: i64,
    /// Search filter (optional).
    pub search: Option<String>,
}

fn default_page() -> i64 {
    1
}
fn default_per_page() -> i64 {
    30
}

/// Query parameters for listing GitLab branches.
#[derive(Debug, Deserialize)]
pub struct ListGitlabBranchesParams {
    /// GitLab project path (namespace/project).
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a GitLab access token.
#[derive(Debug, Deserialize)]
pub struct GitlabTokenExchangeRequest {
    /// The authorization code received from GitLab OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a GitLab access token.
#[derive(Debug, Deserialize)]
pub struct GitlabTokenRefreshRequest {
    /// The refresh token.
    pub refresh_token: String,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A GitLab repository item returned by `list_repositories`.
#[derive(Debug, Serialize)]
pub struct GitlabRepoItem {
    /// Full path with namespace (e.g. `group/project`).
    pub path_with_namespace: String,
    /// Visibility level.
    pub visibility: String,
    /// Default branch.
    pub default_branch: String,
    /// Description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub http_url: String,
    /// SSH clone URL.
    pub ssh_url: String,
}

/// A GitLab branch item.
#[derive(Debug, Serialize)]
pub struct GitlabBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// GitLab token exchange / refresh response.
#[derive(Debug, Serialize)]
pub struct GitlabTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List GitLab repositories accessible to the configured provider.
///
/// Filters git providers by `GitProviderType::Gitlab`, queries the `gitlab`
/// sub-table for credentials, then calls the GitLab API via
/// [`oxploy_providers::GitLabClient::list_repositories`].
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGitlabReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
        })
        .collect();

    if gitlab_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No GitLab providers configured"
        })));
    }

    let mut all_repos = Vec::new();

    for prov in &gitlab_providers {
        let gitlab_config = match oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
        {
            Ok(Some(c)) => c,
            _ => continue,
        };

        let token = match &gitlab_config.access_token {
            Some(t) => t.clone(),
            None => continue,
        };

        let client = oxploy_providers::gitlab::GitLabClient::new(&gitlab_config.gitlab_url, &token);
        let search = params.search.as_deref();

        match client
            .list_repositories(Some(params.page as u32), Some(params.per_page as u32), search)
            .await
        {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "path_with_namespace": r.path_with_namespace,
                        "visibility": r.visibility,
                        "default_branch": r.default_branch,
                        "description": r.description,
                        "http_url_to_repo": r.http_url_to_repo,
                        "ssh_url_to_repo": r.ssh_url_to_repo,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "GitLab repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
    })))
}

/// List branches for a GitLab project.
///
/// Takes the provider ID from the path and the repository (namespace/project)
/// from the query string. Attempts to use [`oxploy_providers::GitLabClient`]
/// if credentials are available on the provider record.
#[instrument(skip_all)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGitlabBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider =
        oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("GitLab provider {provider_id} not found"))
            })?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
    {
        return Err(ApiError::BadRequest("Provider is not a GitLab provider".to_owned()));
    }

    // Look up the GitLab sub-table for credentials.
    let gitlab_config = oxploy_infra::db::entities::gitlab::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound("GitLab OAuth config not found for this provider".into())
        })?;

    let token = gitlab_config
        .access_token
        .ok_or_else(|| ApiError::BadRequest("GitLab provider has no access token".into()))?;

    let client = oxploy_providers::gitlab::GitLabClient::new(&gitlab_config.gitlab_url, &token);

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<GitlabBranchItem> = branches
                .into_iter()
                .map(|b| GitlabBranchItem { name: b.name, commit_sha: b.commit_sha })
                .collect();
            let total = items.len();
            Ok(Json(serde_json::json!({
                "branches": items,
                "total": total,
                "provider_id": provider_id,
                "repo": params.repo,
            })))
        }
        Err(e) => Ok(Json(serde_json::json!({
            "branches": [],
            "total": 0,
            "error": e.to_string()
        }))),
    }
}

/// Exchange an OAuth authorization code for a GitLab access token.
///
/// GitLab's OAuth flow uses the standard authorization code grant:
/// `POST https://gitlab.com/oauth/token` with `grant_type=authorization_code`.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GitlabTokenExchangeRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
        })
        .collect();

    if gitlab_providers.is_empty() {
        return Err(ApiError::NotFound("No GitLab providers configured".to_owned()));
    }

    // Try to find a GitLab config with OAuth credentials to complete the token exchange.
    for prov in &gitlab_providers {
        if let Some(config) = oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await?
        {
            let client_id = match &config.application_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.secret {
                Some(s) => s.clone(),
                None => continue,
            };

            // Exchange the authorization code for an access token via HTTP.
            let token_url = format!("{}/oauth/token", config.gitlab_url.trim_end_matches('/'));
            let client = reqwest::Client::new();
            let resp = client
                .post(&token_url)
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("code", &body.code),
                    ("redirect_uri", &body.redirect_uri),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send()
                .await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        // Update the GitLab config with the new tokens.
                        let mut active: oxploy_infra::db::entities::gitlab::ActiveModel =
                            config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save GitLab tokens: {e}"))
                        })?;
                        return Ok(Json(GitlabTokenResponse {
                            status: "ok".to_owned(),
                            message: "GitLab access token obtained and stored".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "GitLab token exchange failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "GitLab token exchange request failed");
                }
            }
        }
    }

    Err(ApiError::Internal(
        "Could not complete GitLab token exchange — no provider with OAuth credentials found"
            .to_owned(),
    ))
}

/// Refresh an expired GitLab access token.
///
/// Uses GitLab's refresh token grant:
/// `POST https://gitlab.com/oauth/token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GitlabTokenRefreshRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
        })
        .collect();

    if gitlab_providers.is_empty() {
        return Err(ApiError::NotFound("No GitLab providers configured".to_owned()));
    }

    for prov in &gitlab_providers {
        if let Some(config) = oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await?
        {
            let client_id = match &config.application_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.secret {
                Some(s) => s.clone(),
                None => continue,
            };

            let token_url = format!("{}/oauth/token", config.gitlab_url.trim_end_matches('/'));
            let client = reqwest::Client::new();
            let resp = client
                .post(&token_url)
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &body.refresh_token),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send()
                .await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        let mut active: oxploy_infra::db::entities::gitlab::ActiveModel =
                            config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save GitLab tokens: {e}"))
                        })?;
                        return Ok(Json(GitlabTokenResponse {
                            status: "ok".to_owned(),
                            message: "GitLab access token refreshed".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "GitLab token refresh failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "GitLab token refresh request failed");
                }
            }
        }
    }

    Err(ApiError::Internal(
        "Could not refresh GitLab token — no provider with OAuth credentials found".to_owned(),
    ))
}

/// Handle incoming GitLab webhooks.
///
/// Receives raw webhook payload from GitLab, parses the event using the
/// provider library, and triggers a deploy for matching applications on push.
#[instrument(skip_all)]
pub async fn gitlab_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let event =
        oxploy_providers::gitlab::GitLabClient::parse_webhook_payload(&headers, &body, None)
            .map_err(|e| ApiError::BadRequest(format!("Invalid GitLab webhook: {e}")))?;

    tracing::info!(
        kind = ?event.kind,
        repository = %event.repository,
        "received GitLab webhook"
    );

    if event.kind != oxploy_providers::webhook::WebhookEventKind::Push {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": format!("{:?}", event.kind),
            "message": "Only push events trigger deploys",
        })));
    }

    let full_name = &event.repository;
    let branch = event.r#ref.as_deref().unwrap_or("");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    let parts: Vec<&str> = full_name.splitn(2, '/').collect();
    let (payload_owner, payload_repo) = if parts.len() == 2 {
        (parts[0], parts[1])
    } else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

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
        let app_name = app.app_name.clone();

        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("GitLab push to {branch}"),
            format!("/etc/oxploy/logs/{app_name}/deploy.log"),
            Some(app.application_id.clone()),
            None,
        )
        .await;

        if let Ok(deployment) = deployment {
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
                        tracing::info!(deployment_id = %dep_id, "GitLab webhook deploy completed");
                    }
                    Err(e) => {
                        tracing::error!(deployment_id = %dep_id, error = %e, "GitLab webhook deploy failed");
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
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
    })))
}

/// Test GitLab provider connection.
///
/// Maps to: `dokploy/server/api/routers/gitlab.ts` -> `testConnection`
#[instrument(skip_all)]
pub async fn test_gitlab_connection(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitlab_provider = providers
        .into_iter()
        .find(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
        });

    match gitlab_provider {
        Some(prov) => {
            use oxploy_infra::db::entities::gitlab::Entity;
            let gitlab_config = Entity::find()
                .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id))
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let has_token = gitlab_config
                .as_ref()
                .and_then(|c| c.access_token.as_ref())
                .is_some();

            Ok(Json(serde_json::json!({
                "status": if has_token { "ok" } else { "error" },
                "provider": prov.name,
                "has_token": has_token,
            })))
        }
        None => Err(ApiError::NotFound("No GitLab provider configured".to_string())),
    }
}

/// Request body for creating a GitLab provider.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateGitlabProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(url)]
    pub gitlab_url: String,
    #[garde(length(min = 1, max = 512))]
    pub application_id: String,
    #[garde(length(min = 1, max = 512))]
    pub secret: String,
    #[garde(skip)]
    pub organization_id: Option<String>,
    #[garde(skip)]
    pub user_id: Option<String>,
}

/// GitLab provider response item.
#[derive(Debug, Serialize)]
pub struct GitlabProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub gitlab_url: String,
    pub created_at: String,
}

/// Create a new GitLab provider.
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGitlabProviderRequest>,
) -> Result<Json<GitlabProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;

    let org_id = body.organization_id.clone().unwrap_or_default();
    let user_id = body.user_id.clone().unwrap_or_default();

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name.clone(),
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab,
        org_id,
        user_id,
    )
    .await?;

    let gitlab_url = body.gitlab_url.clone();

    // Create the GitLab sub-table record with OAuth credentials.
    let gitlab_record = oxploy_infra::db::entities::gitlab::ActiveModel {
        git_provider_id: sea_orm::Set(provider.git_provider_id.clone()),
        gitlab_url: sea_orm::Set(body.gitlab_url),
        application_id: sea_orm::Set(Some(body.application_id)),
        secret: sea_orm::Set(Some(body.secret)),
        ..Default::default()
    };
    use sea_orm::ActiveModelTrait;
    gitlab_record.insert(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(GitlabProviderResponse {
        id: provider.git_provider_id,
        name: provider.name,
        provider_type: serde_json::to_string(&provider.provider_type).unwrap_or_default(),
        gitlab_url,
        created_at: provider.created_at,
    }))
}

/// List all GitLab providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<GitlabProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
        })
        .collect();

    let mut items = Vec::with_capacity(gitlab_providers.len());
    for p in gitlab_providers {
        let gitlab_url = oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&p.git_provider_id))
            .one(&state.db)
            .await
            .ok()
            .flatten()
            .map(|c| c.gitlab_url)
            .unwrap_or_default();
        items.push(GitlabProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            gitlab_url,
            created_at: p.created_at,
        });
    }
    Ok(Json(items))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // ListGitlabReposParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitlab_repos_params_all_fields() {
        let json = r#"{"page": 3, "per_page": 50, "search": "my-project"}"#;
        let params: ListGitlabReposParams =
            serde_json::from_str(json).expect("deserialize ListGitlabReposParams");
        assert_eq!(params.page, 3);
        assert_eq!(params.per_page, 50);
        assert_eq!(params.search.as_deref(), Some("my-project"));
    }

    #[test]
    fn list_gitlab_repos_params_defaults() {
        let json = r#"{}"#;
        let params: ListGitlabReposParams =
            serde_json::from_str(json).expect("deserialize default ListGitlabReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
        assert!(params.search.is_none());
    }

    #[test]
    fn list_gitlab_repos_params_partial() {
        let json = r#"{"search": "group/subgroup"}"#;
        let params: ListGitlabReposParams =
            serde_json::from_str(json).expect("deserialize partial ListGitlabReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
        assert_eq!(params.search.as_deref(), Some("group/subgroup"));
    }

    // -----------------------------------------------------------------------
    // ListGitlabBranchesParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitlab_branches_params() {
        let json = r#"{"repo": "my-group/my-project"}"#;
        let params: ListGitlabBranchesParams =
            serde_json::from_str(json).expect("deserialize ListGitlabBranchesParams");
        assert_eq!(params.repo, "my-group/my-project");
    }

    // -----------------------------------------------------------------------
    // GitlabTokenExchangeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitlab_token_exchange_request() {
        let json = r#"{
            "code": "abc123def456",
            "redirect_uri": "https://example.com/oauth/callback"
        }"#;
        let req: GitlabTokenExchangeRequest =
            serde_json::from_str(json).expect("deserialize GitlabTokenExchangeRequest");
        assert_eq!(req.code, "abc123def456");
        assert_eq!(req.redirect_uri, "https://example.com/oauth/callback");
    }

    // -----------------------------------------------------------------------
    // GitlabTokenRefreshRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitlab_token_refresh_request() {
        let json = r#"{"refresh_token": "ref_tok_789xyz"}"#;
        let req: GitlabTokenRefreshRequest =
            serde_json::from_str(json).expect("deserialize GitlabTokenRefreshRequest");
        assert_eq!(req.refresh_token, "ref_tok_789xyz");
    }

    // -----------------------------------------------------------------------
    // GitlabRepoItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitlab_repo_item_serialize_full() {
        let item = GitlabRepoItem {
            path_with_namespace: "my-group/my-project".to_string(),
            visibility: "private".to_string(),
            default_branch: "main".to_string(),
            description: Some("A sample project".to_string()),
            http_url: "https://gitlab.com/my-group/my-project.git".to_string(),
            ssh_url: "git@gitlab.com:my-group/my-project.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GitlabRepoItem");
        assert_eq!(val["path_with_namespace"], "my-group/my-project");
        assert_eq!(val["visibility"], "private");
        assert_eq!(val["default_branch"], "main");
        assert_eq!(val["description"], "A sample project");
        assert_eq!(val["http_url"], "https://gitlab.com/my-group/my-project.git");
        assert_eq!(val["ssh_url"], "git@gitlab.com:my-group/my-project.git");
    }

    #[test]
    fn gitlab_repo_item_serialize_no_description() {
        let item = GitlabRepoItem {
            path_with_namespace: "group/repo".to_string(),
            visibility: "public".to_string(),
            default_branch: "develop".to_string(),
            description: None,
            http_url: "https://gitlab.com/group/repo.git".to_string(),
            ssh_url: "git@gitlab.com:group/repo.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GitlabRepoItem no desc");
        assert_eq!(val["description"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // GitlabBranchItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitlab_branch_item_serialize() {
        let item = GitlabBranchItem {
            name: "feature/login".to_string(),
            commit_sha: "a1b2c3d4e5f6".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GitlabBranchItem");
        assert_eq!(val["name"], "feature/login");
        assert_eq!(val["commit_sha"], "a1b2c3d4e5f6");
    }

    // -----------------------------------------------------------------------
    // GitlabTokenResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitlab_token_response_serialize_ok() {
        let resp = GitlabTokenResponse {
            status: "ok".to_string(),
            message: "GitLab access token obtained and stored".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GitlabTokenResponse");
        assert_eq!(val["status"], "ok");
        assert_eq!(val["message"], "GitLab access token obtained and stored");
    }

    #[test]
    fn gitlab_token_response_serialize_empty() {
        let resp = GitlabTokenResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GitlabTokenResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
