//! Maps to: dokploy/routes/git-providers/gitlab.ts
//!
//! GitLab-specific workflow handlers: repository listing, branch listing,
//! OAuth token exchange, and token refresh.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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
pub async fn list_repositories(
    auth: AuthUser,
    Query(_params): Query<ListGitlabReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(
                p.provider_type,
                oxploy_infra::db::entities::enums::GitProviderType::Gitlab
            )
        })
        .collect();

    if gitlab_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No GitLab providers configured"
        })));
    }

    // TODO: Once provider sub-tables store access_token and base_url,
    //       iterate providers and call `GitLabClient::new(base_url, token)`
    //       to fetch actual projects via `/api/v4/projects?membership=true`.
    //       For now, return a structured stub acknowledging the configured providers.

    let provider_names: Vec<String> = gitlab_providers
        .iter()
        .map(|p| p.name.clone())
        .collect();

    tracing::info!(
        providers = ?provider_names,
        "GitLab repository listing requested — provider client integration pending"
    );

    Ok(Json(serde_json::json!({
        "repositories": [],
        "total": 0,
        "configured_providers": provider_names,
        "message": "GitLab repository listing — provider client integration pending"
    })))
}

/// List branches for a GitLab project.
///
/// Takes the provider ID from the path and the repository (namespace/project)
/// from the query string. Attempts to use [`oxploy_providers::GitLabClient`]
/// if credentials are available on the provider record.
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGitlabBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("GitLab provider {provider_id} not found")))?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab
    ) {
        return Err(ApiError::BadRequest(
            "Provider is not a GitLab provider".to_owned(),
        ));
    }

    // TODO: Once provider sub-tables store access_token and base_url,
    //       instantiate `GitLabClient::new(base_url, token)` and call
    //       `client.list_branches(&params.repo)`. For now return a stub.

    tracing::info!(
        provider_id = %provider_id,
        repo = %params.repo,
        "GitLab branch listing requested — provider client integration pending"
    );

    Ok(Json(serde_json::json!({
        "branches": [],
        "total": 0,
        "provider_id": provider_id,
        "repo": params.repo,
        "message": "GitLab branch listing — provider client integration pending"
    })))
}

/// Exchange an OAuth authorization code for a GitLab access token.
///
/// GitLab's OAuth flow uses the standard authorization code grant:
/// `POST https://gitlab.com/oauth/token` with `grant_type=authorization_code`.
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<GitlabTokenExchangeRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let _providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    // TODO: Look up the GitLab provider's client_id and client_secret from
    //       sub-tables, then POST to `{base_url}/oauth/token` with:
    //         grant_type=authorization_code, code, redirect_uri,
    //         client_id, client_secret
    //       Store the returned access_token and refresh_token on the provider record.

    tracing::info!("GitLab OAuth token exchange requested — provider sub-table wiring pending");

    Ok(Json(GitlabTokenResponse {
        status: "acknowledged".to_owned(),
        message: "GitLab OAuth token exchange acknowledged. Full flow requires provider sub-table wiring.".to_owned(),
    }))
}

/// Refresh an expired GitLab access token.
///
/// Uses GitLab's refresh token grant:
/// `POST https://gitlab.com/oauth/token` with `grant_type=refresh_token`.
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<GitlabTokenRefreshRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(
                p.provider_type,
                oxploy_infra::db::entities::enums::GitProviderType::Gitlab
            )
        })
        .collect();

    if gitlab_providers.is_empty() {
        return Err(ApiError::NotFound(
            "No GitLab providers configured".to_owned(),
        ));
    }

    // TODO: Look up the GitLab provider's refresh_token and credentials from
    //       sub-tables, then POST to `{base_url}/oauth/token` with:
    //         grant_type=refresh_token, refresh_token, client_id, client_secret
    //       Update the stored access_token and refresh_token on the provider record.

    let provider_names: Vec<String> = gitlab_providers
        .iter()
        .map(|p| p.name.clone())
        .collect();

    tracing::info!(
        providers = ?provider_names,
        "GitLab token refresh requested — provider sub-table wiring pending"
    );

    Ok(Json(GitlabTokenResponse {
        status: "acknowledged".to_owned(),
        message: format!(
            "GitLab token refresh acknowledged for {} provider(s). Full flow requires provider sub-table wiring.",
            gitlab_providers.len()
        ),
    }))
}
