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
    Query(params): Query<ListGiteaReposParams>,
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

    let mut all_repos = Vec::new();

    for prov in &gitea_providers {
        let gitea_config = match oxploy_infra::db::entities::gitea::Entity::find()
            .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id))
            .one(&state.db)
            .await
        {
            Ok(Some(c)) => c,
            _ => continue,
        };

        let token = match &gitea_config.access_token {
            Some(t) => t.clone(),
            None => continue,
        };

        let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

        match client.list_repositories(Some(params.page as u32), Some(params.per_page as u32)).await {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "full_name": r.full_name,
                        "private": r.private,
                        "default_branch": r.default_branch,
                        "description": r.description,
                        "clone_url": r.clone_url,
                        "ssh_url": r.ssh_url,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Gitea repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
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
    Json(body): Json<GiteaTokenExchangeRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea))
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            let client_id = match &config.client_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.client_secret {
                Some(s) => s.clone(),
                None => continue,
            };

            let token_url = format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http.post(&token_url)
                .header("Accept", "application/json")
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
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel = config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        if let Some(expires) = data.get("expires_in").and_then(|v| v.as_i64()) {
                            active.expires_at = sea_orm::Set(Some(expires as i32));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save Gitea tokens: {e}"))
                        })?;
                        return Ok(Json(GiteaTokenResponse {
                            status: "ok".to_owned(),
                            message: "Gitea access token obtained and stored".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "Gitea token exchange failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "Gitea token exchange request failed");
                }
            }
        }
    }

    Err(ApiError::Internal("Could not complete Gitea token exchange — no provider with OAuth credentials found".to_owned()))
}

/// Refresh an expired Gitea access token.
///
/// Uses Gitea's refresh token grant:
/// `POST {base_url}/login/oauth/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GiteaTokenRefreshRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea))
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            let client_id = match &config.client_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.client_secret {
                Some(s) => s.clone(),
                None => continue,
            };

            let token_url = format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http.post(&token_url)
                .header("Accept", "application/json")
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
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel = config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save Gitea tokens: {e}"))
                        })?;
                        return Ok(Json(GiteaTokenResponse {
                            status: "ok".to_owned(),
                            message: "Gitea access token refreshed".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "Gitea token refresh failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "Gitea token refresh request failed");
                }
            }
        }
    }

    Err(ApiError::Internal("Could not refresh Gitea token — no provider with OAuth credentials found".to_owned()))
}
