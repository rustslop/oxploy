//! Maps to: dokploy/routes/git-providers/gitea.ts
//!
//! Gitea-specific workflow handlers: repository listing, branch listing,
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
#[serde(deny_unknown_fields)]
pub struct GiteaTokenExchangeRequest {
    /// The authorization code received from Gitea OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Gitea access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
/// Filters git providers by `GitProviderType::Gitea`, queries the `gitea`
/// sub-table for credentials, then calls the Gitea API via
/// [`oxploy_providers::GiteaClient::list_repositories`].
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGiteaReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    // Only the providers the caller may use are asked: those they made,
    // those shared with their organization, and for an admin every one of
    // the organization's (GIT-006).
    let organization_id = git_provider::caller_organization(&state.db, &auth).await;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
                && git_provider::may_use(&auth, p, &organization_id)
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
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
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

        match client
            .list_repositories(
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

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
    {
        return Err(ApiError::BadRequest("Provider is not a Gitea provider".to_owned()));
    }

    let gitea_config = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Gitea config not found for this provider".into()))?;

    let token = gitea_config
        .access_token
        .ok_or_else(|| ApiError::BadRequest("Gitea provider has no access token".into()))?;

    let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

    // params.repo is expected as "owner/repo"
    let (owner, repo) = params.repo.split_once('/').unwrap_or((&params.repo, &params.repo));

    match client.list_branches(owner, repo).await {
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
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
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

            let token_url =
                format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http
                .post(&token_url)
                .header("Accept", "application/json")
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
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel =
                            config.into();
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

    Err(ApiError::Internal(
        "Could not complete Gitea token exchange — no provider with OAuth credentials found"
            .to_owned(),
    ))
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
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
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

            let token_url =
                format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http
                .post(&token_url)
                .header("Accept", "application/json")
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
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel =
                            config.into();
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

    Err(ApiError::Internal(
        "Could not refresh Gitea token — no provider with OAuth credentials found".to_owned(),
    ))
}

/// Test a Gitea provider (GIT-005).
///
/// The host is asked for the first page of the repositories the stored
/// credentials may read, and what went wrong is said in the host's own words
/// when it did not answer them.
pub(crate) async fn test_connection(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<GitProviderTestResponse, ApiError> {
    let config = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await?;
    let Some(config) = config else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider has no Gitea account",
        ));
    };
    let Some(token) = config.access_token.as_deref().filter(|t| !t.is_empty()) else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider's Gitea account has no access token: authorize it with Gitea first",
        ));
    };
    let client = oxploy_providers::gitea::GiteaClient::new(&config.gitea_url, token);
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle incoming Gitea webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). Gitea signs payloads with an HMAC
/// `X-Gitea-Signature`, but the oxploy `gitea` entity has no column to
/// store that secret yet — so this endpoint FAILS CLOSED (decider round 6
/// stopgap): it returns 503 unless `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true`
/// explicitly opts back into warn-and-accept (a warning is logged whenever
/// the opt-in is active). Full signature verification lands with a future
/// per-provider secret-column migration (defer #13). Ping events,
/// `[skip ci]` commit messages, and watch-path gating are honored.
#[instrument(skip_all)]
pub async fn gitea_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Fail-closed stopgap (decider round 6): no secret column exists yet.
    if !super::git_provider::webhook_unsigned_allowed() {
        return Err(super::git_provider::webhook_unsigned_rejected("Gitea"));
    }

    let event_header = headers
        .get("x-gitea-event")
        .or_else(|| headers.get("x-gogs-event"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();

    // Ping handshake (task 2).
    if event_header.eq_ignore_ascii_case("ping") {
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "Ping received, webhook is active",
        })));
    }

    let event = oxploy_providers::gitea::GiteaClient::parse_webhook_payload(&headers, &body, None)
        .map_err(|e| ApiError::BadRequest(format!("Invalid Gitea webhook: {e}")))?;

    tracing::info!(
        kind = ?event.kind,
        repository = %event.repository,
        "received Gitea webhook"
    );

    if event.kind != oxploy_providers::webhook::WebhookEventKind::Push {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": format!("{:?}", event.kind),
            "message": "Only push events trigger deploys",
        })));
    }

    let full_name = &event.repository;
    // Gitea sends the full ref ("refs/heads/main").
    let ref_str = event.r#ref.as_deref().unwrap_or("");
    let branch = ref_str.strip_prefix("refs/heads/").unwrap_or(ref_str);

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
        oxploy_providers::webhook::GitProvider::Gitea,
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
        oxploy_providers::webhook::GitProvider::Gitea,
        &event.raw_body,
    );

    let triggered = super::git_provider::spawn_matching_deploys(
        &state,
        "Gitea",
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
    // ListGiteaReposParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitea_repos_params_all_fields() {
        let json = r#"{"page": 2, "per_page": 10}"#;
        let params: ListGiteaReposParams =
            serde_json::from_str(json).expect("deserialize ListGiteaReposParams");
        assert_eq!(params.page, 2);
        assert_eq!(params.per_page, 10);
    }

    #[test]
    fn list_gitea_repos_params_defaults() {
        let json = r#"{}"#;
        let params: ListGiteaReposParams =
            serde_json::from_str(json).expect("deserialize default ListGiteaReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
    }

    // -----------------------------------------------------------------------
    // ListGiteaBranchesParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitea_branches_params() {
        let json = r#"{"repo": "gitea-org/gitea-app"}"#;
        let params: ListGiteaBranchesParams =
            serde_json::from_str(json).expect("deserialize ListGiteaBranchesParams");
        assert_eq!(params.repo, "gitea-org/gitea-app");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenExchangeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_exchange_request() {
        let json = r#"{
            "code": "auth_code_xyz",
            "redirect_uri": "https://myapp.example.com/gitea/callback"
        }"#;
        let req: GiteaTokenExchangeRequest =
            serde_json::from_str(json).expect("deserialize GiteaTokenExchangeRequest");
        assert_eq!(req.code, "auth_code_xyz");
        assert_eq!(req.redirect_uri, "https://myapp.example.com/gitea/callback");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenRefreshRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_refresh_request() {
        let json = r#"{"refresh_token": "gitea_refresh_abc123"}"#;
        let req: GiteaTokenRefreshRequest =
            serde_json::from_str(json).expect("deserialize GiteaTokenRefreshRequest");
        assert_eq!(req.refresh_token, "gitea_refresh_abc123");
    }

    // -----------------------------------------------------------------------
    // GiteaRepoItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_repo_item_serialize_full() {
        let item = GiteaRepoItem {
            full_name: "myorg/myrepo".to_string(),
            private: true,
            default_branch: "main".to_string(),
            description: Some("A private Gitea repo".to_string()),
            clone_url: "https://gitea.example.com/myorg/myrepo.git".to_string(),
            ssh_url: "git@gitea.example.com:myorg/myrepo.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GiteaRepoItem");
        assert_eq!(val["full_name"], "myorg/myrepo");
        assert_eq!(val["private"], true);
        assert_eq!(val["default_branch"], "main");
        assert_eq!(val["description"], "A private Gitea repo");
        assert_eq!(val["clone_url"], "https://gitea.example.com/myorg/myrepo.git");
        assert_eq!(val["ssh_url"], "git@gitea.example.com:myorg/myrepo.git");
    }

    #[test]
    fn gitea_repo_item_serialize_public_no_description() {
        let item = GiteaRepoItem {
            full_name: "public/repo".to_string(),
            private: false,
            default_branch: "master".to_string(),
            description: None,
            clone_url: "https://gitea.example.com/public/repo.git".to_string(),
            ssh_url: "git@gitea.example.com:public/repo.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize public GiteaRepoItem");
        assert_eq!(val["private"], false);
        assert_eq!(val["description"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // GiteaBranchItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_branch_item_serialize() {
        let item = GiteaBranchItem {
            name: "release/v2".to_string(),
            commit_sha: "deadbeef1234".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GiteaBranchItem");
        assert_eq!(val["name"], "release/v2");
        assert_eq!(val["commit_sha"], "deadbeef1234");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_response_serialize_ok() {
        let resp = GiteaTokenResponse {
            status: "ok".to_string(),
            message: "Gitea access token obtained and stored".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GiteaTokenResponse");
        assert_eq!(val["status"], "ok");
        assert_eq!(val["message"], "Gitea access token obtained and stored");
    }

    #[test]
    fn gitea_token_response_serialize_empty() {
        let resp = GiteaTokenResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GiteaTokenResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
