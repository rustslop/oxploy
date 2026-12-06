//! Maps to: dokploy/routes/git-providers/bitbucket.ts
//!
//! Bitbucket-specific workflow handlers: repository listing, branch listing,
//! OAuth token exchange, token refresh, and webhook receiver.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider::{self, GitProviderTestResponse};
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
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
#[serde(deny_unknown_fields)]
pub struct BitbucketTokenExchangeRequest {
    /// The authorization code received from Bitbucket OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Bitbucket access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
/// Filters git providers by `GitProviderType::Bitbucket`, queries the
/// `bitbucket` sub-table for credentials, then calls the Bitbucket API via
/// [`oxploy_providers::BitbucketClient::list_repositories`].
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListBitbucketReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    // Only the providers the caller may use are asked: those they made,
    // those shared with their organization, and for an admin every one of
    // the organization's (GIT-006).
    let organization_id = git_provider::caller_organization(&state.db, &auth).await;
    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
                && git_provider::may_use(&auth, p, &organization_id)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No Bitbucket providers configured"
        })));
    }

    let mut all_repos = Vec::new();

    for prov in &bitbucket_providers {
        let bb_config = match oxploy_infra::db::entities::bitbucket::Entity::find()
            .filter(
                oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                    .eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
        {
            Ok(Some(c)) => c,
            _ => continue,
        };

        // API-token auth is preferred; the app-password flow is deprecated
        // upstream (notifications-git task 9).
        let client = if let Some(token) = bb_config.api_token.as_deref().filter(|t| !t.is_empty()) {
            oxploy_providers::bitbucket::BitbucketClient::with_api_token(token)
        } else {
            let username = match &bb_config.bitbucket_username {
                Some(u) => u.clone(),
                None => continue,
            };
            let app_password = match &bb_config.app_password {
                Some(p) => p.clone(),
                None => continue,
            };
            oxploy_providers::bitbucket::BitbucketClient::new(&username, &app_password)
        };
        let workspace = bb_config.bitbucket_workspace_name.as_deref();

        match client
            .list_repositories(
                workspace,
                Some(super::valid_page(params.page, "page")?),
                Some(super::valid_page(params.per_page, "per_page")?),
            )
            .await
        {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "full_name": r.full_name,
                        "private": r.private,
                        "main_branch": r.main_branch,
                        "description": r.description,
                        "clone_links": r.clone_links,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Bitbucket repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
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

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
    ) {
        return Err(ApiError::BadRequest("Provider is not a Bitbucket provider".to_owned()));
    }

    let bb_config = oxploy_infra::db::entities::bitbucket::Entity::find()
        .filter(
            oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                .eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Bitbucket config not found for this provider".into()))?;

    let client = if let Some(token) = bb_config.api_token.as_deref().filter(|t| !t.is_empty()) {
        oxploy_providers::bitbucket::BitbucketClient::with_api_token(token)
    } else {
        let username = bb_config
            .bitbucket_username
            .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no username".into()))?;
        let app_password = bb_config
            .app_password
            .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no app password".into()))?;
        oxploy_providers::bitbucket::BitbucketClient::new(&username, &app_password)
    };

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<serde_json::Value> = branches
                .into_iter()
                .map(|b| serde_json::json!({"name": b.name, "commit_sha": b.commit_sha}))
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

/// Exchange an OAuth authorization code for a Bitbucket access token.
///
/// Bitbucket Cloud uses OAuth 2.0 authorization code grant:
/// `POST https://bitbucket.org/site/oauth2/access_token`.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<BitbucketTokenExchangeRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    // Bitbucket integration uses app password authentication, not OAuth.
    // The bitbucket entity stores username + app_password/api_token, not OAuth credentials.
    Ok(Json(BitbucketTokenResponse {
        status: "not_applicable".to_owned(),
        message: "Bitbucket integration uses app password authentication, not OAuth. Configure your Bitbucket provider with a username and app password instead.".to_owned(),
    }))
}

/// Refresh an expired Bitbucket access token.
///
/// Uses Bitbucket's refresh token grant:
/// `POST https://bitbucket.org/site/oauth2/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<BitbucketTokenRefreshRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    // Bitbucket uses app password auth — no OAuth tokens to refresh.
    Ok(Json(BitbucketTokenResponse {
        status: "not_applicable".to_owned(),
        message: "Bitbucket integration uses app password authentication. App passwords do not expire — reconfigure with a new app password if needed.".to_owned(),
    }))
}

/// Test a Bitbucket provider (GIT-005).
///
/// The host is asked for the first page of the repositories the stored
/// credentials may read, and what went wrong is said in the host's own words
/// when it did not answer them.
pub(crate) async fn test_connection(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<GitProviderTestResponse, ApiError> {
    let config = oxploy_infra::db::entities::bitbucket::Entity::find()
        .filter(
            oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                .eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await?;
    let Some(config) = config else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider has no Bitbucket account",
        ));
    };
    let client = if let Some(token) = config.api_token.as_deref().filter(|t| !t.is_empty()) {
        oxploy_providers::bitbucket::BitbucketClient::with_api_token(token)
    } else {
        match (config.bitbucket_username.as_deref(), config.app_password.as_deref()) {
            (Some(username), Some(password)) if !username.is_empty() && !password.is_empty() => {
                oxploy_providers::bitbucket::BitbucketClient::new(username, password)
            }
            _ => {
                return Ok(GitProviderTestResponse::not_configured(
                    provider,
                    "The provider's Bitbucket account has neither an API token nor a username with an app password",
                ));
            }
        }
    };
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle incoming Bitbucket webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). Bitbucket signs payloads with a request-
/// body HMAC, but the oxploy `bitbucket` entity has no column to store
/// that secret yet — so this endpoint FAILS CLOSED (decider round 6
/// stopgap): it returns 503 unless `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true`
/// explicitly opts back into warn-and-accept (a warning is logged whenever
/// the opt-in is active). Full signature verification lands with a future
/// per-provider secret-column migration (defer #13). `[skip ci]` commit
/// messages and watch-path gating are honored.
#[instrument(skip_all)]
pub async fn bitbucket_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Fail-closed stopgap (decider round 6): no secret column exists yet.
    if !super::git_provider::webhook_unsigned_allowed() {
        return Err(super::git_provider::webhook_unsigned_rejected("Bitbucket"));
    }

    let event =
        oxploy_providers::bitbucket::BitbucketClient::parse_webhook_payload(&headers, &body, None)
            .map_err(|e| ApiError::BadRequest(format!("Invalid Bitbucket webhook: {e}")))?;

    tracing::info!(
        kind = ?event.kind,
        repository = %event.repository,
        "received Bitbucket webhook"
    );

    if event.kind != oxploy_providers::webhook::WebhookEventKind::Push {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": format!("{:?}", event.kind),
            "message": "Only push events trigger deploys",
        })));
    }

    let full_name = &event.repository;
    // Bitbucket push changes carry the bare branch name in `new.name`.
    let branch = event.r#ref.as_deref().unwrap_or("");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    let Some((payload_owner, payload_repo)) = full_name.split_once('/') else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

    // Skip-ci keyword gate (task 2).
    let commit_message = oxploy_providers::webhook::push_commit_message(
        oxploy_providers::webhook::GitProvider::Bitbucket,
        &event.raw_body,
    );
    if oxploy_providers::webhook::has_skip_keyword(&commit_message) {
        return Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
        })));
    }

    // Watch-path gating (task 3).
    let changed_files = oxploy_providers::webhook::push_changed_files(
        oxploy_providers::webhook::GitProvider::Bitbucket,
        &event.raw_body,
    );

    let triggered = super::git_provider::spawn_matching_deploys(
        &state,
        "Bitbucket",
        payload_owner,
        payload_repo,
        branch,
        &changed_files,
    )
    .await?;

    if triggered.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": format!("No applications found for {full_name} branch {branch}"),
        })));
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // ListBitbucketReposParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_bitbucket_repos_params_all_fields() {
        let json = r#"{"page": 5, "per_page": 25}"#;
        let params: ListBitbucketReposParams =
            serde_json::from_str(json).expect("deserialize ListBitbucketReposParams");
        assert_eq!(params.page, 5);
        assert_eq!(params.per_page, 25);
    }

    #[test]
    fn list_bitbucket_repos_params_defaults() {
        let json = r#"{}"#;
        let params: ListBitbucketReposParams =
            serde_json::from_str(json).expect("deserialize default ListBitbucketReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
    }

    // -----------------------------------------------------------------------
    // ListBitbucketBranchesParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_bitbucket_branches_params() {
        let json = r#"{"repo": "my-workspace/my-repo-slug"}"#;
        let params: ListBitbucketBranchesParams =
            serde_json::from_str(json).expect("deserialize ListBitbucketBranchesParams");
        assert_eq!(params.repo, "my-workspace/my-repo-slug");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenExchangeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_exchange_request() {
        let json = r#"{
            "code": "bb_auth_code_999",
            "redirect_uri": "https://myapp.example.com/bitbucket/callback"
        }"#;
        let req: BitbucketTokenExchangeRequest =
            serde_json::from_str(json).expect("deserialize BitbucketTokenExchangeRequest");
        assert_eq!(req.code, "bb_auth_code_999");
        assert_eq!(req.redirect_uri, "https://myapp.example.com/bitbucket/callback");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenRefreshRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_refresh_request() {
        let json = r#"{"refresh_token": "bb_refresh_tok_123"}"#;
        let req: BitbucketTokenRefreshRequest =
            serde_json::from_str(json).expect("deserialize BitbucketTokenRefreshRequest");
        assert_eq!(req.refresh_token, "bb_refresh_tok_123");
    }

    // -----------------------------------------------------------------------
    // BitbucketRepoItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_repo_item_serialize_full() {
        let item = BitbucketRepoItem {
            full_name: "myworkspace/myrepo".to_string(),
            private: true,
            main_branch: "main".to_string(),
            description: Some("A Bitbucket repository".to_string()),
            clone_url: Some("https://bitbucket.org/myworkspace/myrepo.git".to_string()),
        };
        let val = serde_json::to_value(&item).expect("serialize BitbucketRepoItem");
        assert_eq!(val["full_name"], "myworkspace/myrepo");
        assert_eq!(val["private"], true);
        assert_eq!(val["main_branch"], "main");
        assert_eq!(val["description"], "A Bitbucket repository");
        assert_eq!(val["clone_url"], "https://bitbucket.org/myworkspace/myrepo.git");
    }

    #[test]
    fn bitbucket_repo_item_serialize_public_no_description_no_clone() {
        let item = BitbucketRepoItem {
            full_name: "workspace/public-repo".to_string(),
            private: false,
            main_branch: "develop".to_string(),
            description: None,
            clone_url: None,
        };
        let val = serde_json::to_value(&item).expect("serialize public BitbucketRepoItem");
        assert_eq!(val["private"], false);
        assert_eq!(val["description"], serde_json::Value::Null);
        assert_eq!(val["clone_url"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // BitbucketBranchItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_branch_item_serialize() {
        let item = BitbucketBranchItem {
            name: "feature/bitbucket-auth".to_string(),
            commit_sha: "ff00aabbccdd".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize BitbucketBranchItem");
        assert_eq!(val["name"], "feature/bitbucket-auth");
        assert_eq!(val["commit_sha"], "ff00aabbccdd");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_response_serialize_not_applicable() {
        let resp = BitbucketTokenResponse {
            status: "not_applicable".to_string(),
            message: "Bitbucket integration uses app password authentication, not OAuth."
                .to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize BitbucketTokenResponse");
        assert_eq!(val["status"], "not_applicable");
        assert_eq!(
            val["message"],
            "Bitbucket integration uses app password authentication, not OAuth."
        );
    }

    #[test]
    fn bitbucket_token_response_serialize_empty() {
        let resp = BitbucketTokenResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty BitbucketTokenResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
