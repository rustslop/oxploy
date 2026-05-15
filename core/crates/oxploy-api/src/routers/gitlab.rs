//! Maps to: dokploy/routes/git-providers/gitlab.ts
//!
//! GitLab-specific workflow handlers: repository listing, branch listing,
//! OAuth token exchange, and token refresh.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::Json;
use axum::extract::{Path, Query, State};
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
/// Filters git providers by `GitProviderType::Gitlab`, then attempts to
/// call the GitLab API via [`oxploy_providers::GitLabClient`]. If the
/// provider does not have an access token stored yet (sub-tables not wired),
/// returns a structured stub response.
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
            .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id))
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

        match client.list_repositories(Some(params.page as u32), Some(params.per_page as u32), search).await {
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
        .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("GitLab OAuth config not found for this provider".into()))?;

    let token = gitlab_config.access_token
        .ok_or_else(|| ApiError::BadRequest("GitLab provider has no access token".into()))?;

    let client = oxploy_providers::gitlab::GitLabClient::new(&gitlab_config.gitlab_url, &token);

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<GitlabBranchItem> = branches.into_iter().map(|b| GitlabBranchItem {
                name: b.name,
                commit_sha: b.commit_sha,
            }).collect();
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
        .filter(|p| matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab))
        .collect();

    if gitlab_providers.is_empty() {
        return Err(ApiError::NotFound("No GitLab providers configured".to_owned()));
    }

    // Try to find a GitLab config with OAuth credentials to complete the token exchange.
    for prov in &gitlab_providers {
        if let Some(config) = oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id))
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
            let resp = client.post(&token_url)
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("code", &body.code),
                    ("redirect_uri", &body.redirect_uri),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send().await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        // Update the GitLab config with the new tokens.
                        let mut active: oxploy_infra::db::entities::gitlab::ActiveModel = config.into();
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

    Err(ApiError::Internal("Could not complete GitLab token exchange — no provider with OAuth credentials found".to_owned()))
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
        .filter(|p| matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab))
        .collect();

    if gitlab_providers.is_empty() {
        return Err(ApiError::NotFound("No GitLab providers configured".to_owned()));
    }

    for prov in &gitlab_providers {
        if let Some(config) = oxploy_infra::db::entities::gitlab::Entity::find()
            .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&prov.git_provider_id))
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
            let resp = client.post(&token_url)
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &body.refresh_token),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send().await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        let mut active: oxploy_infra::db::entities::gitlab::ActiveModel = config.into();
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

    Err(ApiError::Internal("Could not refresh GitLab token — no provider with OAuth credentials found".to_owned()))
}
