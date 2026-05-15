//! Maps to: dokploy/routes/git-providers/gitea.ts
//!
//! Gitea-specific workflow handlers: repository listing, branch listing,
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

/// Query parameters for listing Gitea repositories.
#[derive(Debug, Deserialize)]
pub struct ListGiteaReposParams {
    /// Page number (1-based).
    #[serde(default = "default_page")]
    pub page: i64,
    /// Items per page.
    #[serde(default = "default_per_page")]
    pub per_page: i64,
}

fn default_page() -> i64 {
    1
}
fn default_per_page() -> i64 {
    30
}

/// Query parameters for listing Gitea branches.
#[derive(Debug, Deserialize)]
pub struct ListGiteaBranchesParams {
    /// Gitea repository full name (owner/repo).
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Gitea access token.
#[derive(Debug, Deserialize)]
pub struct GiteaTokenExchangeRequest {
    /// The authorization code received from Gitea OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Gitea access token.
#[derive(Debug, Deserialize)]
pub struct GiteaTokenRefreshRequest {
    /// The refresh token.
    pub refresh_token: String,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A Gitea repository item returned by `list_repositories`.
#[derive(Debug, Serialize)]
pub struct GiteaRepoItem {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Default branch.
    pub default_branch: String,
    /// Description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub clone_url: String,
    /// SSH clone URL.
    pub ssh_url: String,
}

/// A Gitea branch item.
#[derive(Debug, Serialize)]
pub struct GiteaBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// Gitea token exchange / refresh response.
#[derive(Debug, Serialize)]
pub struct GiteaTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List Gitea repositories accessible to the configured provider.
///
/// Filters git providers by `GitProviderType::Gitea`, then attempts to
/// call the Gitea API via [`oxploy_providers::GiteaClient`]. If the
/// provider does not have a token stored yet (sub-tables not wired),
/// returns a structured stub response.
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(_params): Query<ListGiteaReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No Gitea providers configured"
        })));
    }

    // TODO: Once provider sub-tables store base_url and token,
    //       iterate providers and call `GiteaClient::new(base_url, token)`
    //       to fetch actual repos via `/api/v1/user/repos`.
    //       For now, return a structured stub acknowledging the configured providers.

    let provider_names: Vec<String> = gitea_providers.iter().map(|p| p.name.clone()).collect();

    tracing::info!(
        providers = ?provider_names,
        "Gitea repository listing requested — provider client integration pending"
    );

    Ok(Json(serde_json::json!({
        "repositories": [],
        "total": 0,
        "configured_providers": provider_names,
        "message": "Gitea repository listing — provider client integration pending"
    })))
}

/// List branches for a Gitea repository.
///
/// Takes the provider ID from the path and the repository (owner/repo)
/// from the query string. Attempts to use [`oxploy_providers::GiteaClient`]
/// if credentials are available on the provider record.
#[instrument(skip_all)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGiteaBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider =
        oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("Gitea provider {provider_id} not found")))?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
    {
        return Err(ApiError::BadRequest("Provider is not a Gitea provider".to_owned()));
    }

    let gitea_config = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Gitea config not found for this provider".into()))?;

    let token = gitea_config.access_token
        .ok_or_else(|| ApiError::BadRequest("Gitea provider has no access token".into()))?;

    let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

    // params.repo is expected as "owner/repo"
    let (owner, repo) = params.repo
        .split_once('/')
        .unwrap_or((&params.repo, &params.repo));

    match client.list_branches(owner, repo).await {
        Ok(branches) => {
            let items: Vec<serde_json::Value> = branches.into_iter().map(|b| {
                serde_json::json!({"name": b.name, "commit_sha": b.commit_sha})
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

/// Exchange an OAuth authorization code for a Gitea access token.
///
/// Gitea uses OAuth 2.0 authorization code grant:
/// `POST {base_url}/login/oauth/access_token`.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<GiteaTokenExchangeRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let _providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    // TODO: Look up the Gitea provider's client_id, client_secret, and base_url from
    //       sub-tables, then POST to `{base_url}/login/oauth/access_token` with:
    //         grant_type=authorization_code, code, redirect_uri,
    //         client_id, client_secret
    //       Store the returned access_token and refresh_token on the provider record.

    tracing::info!("Gitea OAuth token exchange requested — provider sub-table wiring pending");

    Ok(Json(GiteaTokenResponse {
        status: "acknowledged".to_owned(),
        message:
            "Gitea OAuth token exchange acknowledged. Full flow requires provider sub-table wiring."
                .to_owned(),
    }))
}

/// Refresh an expired Gitea access token.
///
/// Uses Gitea's refresh token grant:
/// `POST {base_url}/login/oauth/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<GiteaTokenRefreshRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    // TODO: Look up the Gitea provider's refresh_token, credentials, and base_url from
    //       sub-tables, then POST to `{base_url}/login/oauth/access_token` with:
    //         grant_type=refresh_token, refresh_token, client_id, client_secret
    //       Update the stored access_token and refresh_token on the provider record.

    let provider_names: Vec<String> = gitea_providers.iter().map(|p| p.name.clone()).collect();

    tracing::info!(
        providers = ?provider_names,
        "Gitea token refresh requested — provider sub-table wiring pending"
    );

    Ok(Json(GiteaTokenResponse {
        status: "acknowledged".to_owned(),
        message: format!(
            "Gitea token refresh acknowledged for {} provider(s). Full flow requires provider sub-table wiring.",
            gitea_providers.len()
        ),
    }))
}
