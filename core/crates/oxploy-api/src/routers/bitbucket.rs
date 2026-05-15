//! Maps to: dokploy/routes/git-providers/bitbucket.ts
//!
//! Bitbucket-specific workflow handlers: repository listing, branch listing,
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

/// Query parameters for listing Bitbucket repositories.
#[derive(Debug, Deserialize)]
pub struct ListBitbucketReposParams {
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

/// Query parameters for listing Bitbucket branches.
#[derive(Debug, Deserialize)]
pub struct ListBitbucketBranchesParams {
    /// Bitbucket repository slug (workspace/repo-slug).
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Bitbucket access token.
#[derive(Debug, Deserialize)]
pub struct BitbucketTokenExchangeRequest {
    /// The authorization code received from Bitbucket OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Bitbucket access token.
#[derive(Debug, Deserialize)]
pub struct BitbucketTokenRefreshRequest {
    /// The refresh token.
    pub refresh_token: String,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A Bitbucket repository item returned by `list_repositories`.
#[derive(Debug, Serialize)]
pub struct BitbucketRepoItem {
    /// Full name (e.g. `workspace/repo-slug`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Main branch.
    pub main_branch: String,
    /// Description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub clone_url: Option<String>,
}

/// A Bitbucket branch item.
#[derive(Debug, Serialize)]
pub struct BitbucketBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// Bitbucket token exchange / refresh response.
#[derive(Debug, Serialize)]
pub struct BitbucketTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List Bitbucket repositories accessible to the configured provider.
///
/// Filters git providers by `GitProviderType::Bitbucket`, then attempts to
/// call the Bitbucket API via [`oxploy_providers::BitbucketClient`]. If the
/// provider does not have credentials stored yet (sub-tables not wired),
/// returns a structured stub response.
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(_params): Query<ListBitbucketReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No Bitbucket providers configured"
        })));
    }

    // TODO: Once provider sub-tables store username and app_password (or OAuth token),
    //       iterate providers and call `BitbucketClient::new(username, app_password)`
    //       to fetch actual repositories via `/2.0/repositories?role=member`.
    //       For now, return a structured stub acknowledging the configured providers.

    let provider_names: Vec<String> = bitbucket_providers.iter().map(|p| p.name.clone()).collect();

    tracing::info!(
        providers = ?provider_names,
        "Bitbucket repository listing requested — provider client integration pending"
    );

    Ok(Json(serde_json::json!({
        "repositories": [],
        "total": 0,
        "configured_providers": provider_names,
        "message": "Bitbucket repository listing — provider client integration pending"
    })))
}

/// List branches for a Bitbucket repository.
///
/// Takes the provider ID from the path and the repository (workspace/repo-slug)
/// from the query string. Attempts to use [`oxploy_providers::BitbucketClient`]
/// if credentials are available on the provider record.
#[instrument(skip_all)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListBitbucketBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider =
        oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("Bitbucket provider {provider_id} not found"))
            })?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
    ) {
        return Err(ApiError::BadRequest("Provider is not a Bitbucket provider".to_owned()));
    }

    let bb_config = oxploy_infra::db::entities::bitbucket::Entity::find()
        .filter(oxploy_infra::db::entities::bitbucket::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Bitbucket config not found for this provider".into()))?;

    let username = bb_config.bitbucket_username
        .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no username".into()))?;
    let app_password = bb_config.app_password
        .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no app password".into()))?;

    let client = oxploy_providers::bitbucket::BitbucketClient::new(&username, &app_password);

    match client.list_branches(&params.repo).await {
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

/// Exchange an OAuth authorization code for a Bitbucket access token.
///
/// Bitbucket Cloud uses OAuth 2.0 authorization code grant:
/// `POST https://bitbucket.org/site/oauth2/access_token`.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<BitbucketTokenExchangeRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let _providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    // TODO: Look up the Bitbucket provider's client_id and client_secret from
    //       sub-tables, then POST to `https://bitbucket.org/site/oauth2/access_token`
    //       with: grant_type=authorization_code, code, redirect_uri
    //       (Basic auth with client_id:client_secret).
    //       Store the returned access_token and refresh_token on the provider record.

    tracing::info!("Bitbucket OAuth token exchange requested — provider sub-table wiring pending");

    Ok(Json(BitbucketTokenResponse {
        status: "acknowledged".to_owned(),
        message: "Bitbucket OAuth token exchange acknowledged. Full flow requires provider sub-table wiring.".to_owned(),
    }))
}

/// Refresh an expired Bitbucket access token.
///
/// Uses Bitbucket's refresh token grant:
/// `POST https://bitbucket.org/site/oauth2/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(_body): Json<BitbucketTokenRefreshRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Err(ApiError::NotFound("No Bitbucket providers configured".to_owned()));
    }

    // TODO: Look up the Bitbucket provider's refresh_token and credentials from
    //       sub-tables, then POST to `https://bitbucket.org/site/oauth2/access_token`
    //       with: grant_type=refresh_token, refresh_token
    //       (Basic auth with client_id:client_secret).
    //       Update the stored access_token and refresh_token on the provider record.

    let provider_names: Vec<String> = bitbucket_providers.iter().map(|p| p.name.clone()).collect();

    tracing::info!(
        providers = ?provider_names,
        "Bitbucket token refresh requested — provider sub-table wiring pending"
    );

    Ok(Json(BitbucketTokenResponse {
        status: "acknowledged".to_owned(),
        message: format!(
            "Bitbucket token refresh acknowledged for {} provider(s). Full flow requires provider sub-table wiring.",
            bitbucket_providers.len()
        ),
    }))
}
