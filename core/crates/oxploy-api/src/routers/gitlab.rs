//! Maps to: dokploy/routes/git-providers/gitlab.ts
//!
//! GitLab-specific workflow handlers: repository listing, branch listing,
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
#[serde(deny_unknown_fields)]
pub struct GitlabTokenExchangeRequest {
    /// The authorization code received from GitLab OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a GitLab access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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

    // Only the providers the caller may use are asked: those they made,
    // those shared with their organization, and for an admin every one of
    // the organization's (GIT-006).
    let organization_id = git_provider::caller_organization(&state.db, &auth).await;
    let gitlab_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
                && git_provider::may_use(&auth, p, &organization_id)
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
            .list_repositories(
                Some(super::valid_page(params.page, "page")?),
                Some(super::valid_page(params.per_page, "per_page")?),
                search,
            )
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

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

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

/// Test a GitLab provider (GIT-005).
///
/// The host is asked for the first page of the repositories the stored
/// credentials may read, and what went wrong is said in the host's own words
/// when it did not answer them.
pub(crate) async fn test_connection(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<GitProviderTestResponse, ApiError> {
    let config = oxploy_infra::db::entities::gitlab::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await?;
    let Some(config) = config else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider has no GitLab account",
        ));
    };
    let Some(token) = config.access_token.as_deref().filter(|t| !t.is_empty()) else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider's GitLab account has no access token: authorize it with GitLab first",
        ));
    };
    let client = oxploy_providers::gitlab::GitLabClient::new(&config.gitlab_url, token);
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle incoming GitLab webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). GitLab signs payloads with a shared
/// `X-Gitlab-Token`, but the oxploy `gitlab` entity has no column to store
/// that secret yet — so this endpoint FAILS CLOSED (decider round 6
/// stopgap): it returns 503 unless `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true`
/// explicitly opts back into warn-and-accept (a warning is logged whenever
/// the opt-in is active). Full token verification lands with a future
/// per-provider secret-column migration (defer #13). The endpoint honors
/// ping events, `[skip ci]` commit messages, and watch-path gating.
#[instrument(skip_all)]
pub async fn gitlab_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Fail-closed stopgap (decider round 6): no secret column exists yet.
    if !super::git_provider::webhook_unsigned_allowed() {
        return Err(super::git_provider::webhook_unsigned_rejected("GitLab"));
    }

    let event_header =
        headers.get("x-gitlab-event").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();

    // Ping handshake (task 2).
    if event_header.eq_ignore_ascii_case("ping") || event_header.eq_ignore_ascii_case("ping hook") {
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "Ping received, webhook is active",
        })));
    }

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
    // GitLab sends the full ref ("refs/heads/main").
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
        oxploy_providers::webhook::GitProvider::Gitlab,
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
        oxploy_providers::webhook::GitProvider::Gitlab,
        &event.raw_body,
    );

    let triggered = super::git_provider::spawn_matching_deploys(
        &state,
        "GitLab",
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
