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
use crate::routers::git_provider::{self, CodeExchange, GitProviderTestResponse};
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_jobs::git_token::{self, TokenHost};
use oxploy_providers::token_refresh::TokenError;
use tracing::{instrument, warn};

// ---------------------------------------------------------------------------
// Query / body types
// ---------------------------------------------------------------------------

/// Query parameters for listing GitLab repositories.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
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
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListGitlabBranchesParams {
    /// GitLab project path (namespace/project), each segment of letters,
    /// digits, `.`, `-` and `_`.
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a GitLab access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GitlabTokenExchangeRequest {
    /// The authorization code received from GitLab OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a GitLab access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitlabBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// The branches of a GitLab project, or why GitLab answered none.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitlabBranchesResponse {
    /// The branches of the project.
    pub branches: Vec<GitlabBranchItem>,
    /// How many branches the project has.
    pub total: usize,
    /// The GitLab provider the branches were read through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The project, in `namespace/project` form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Why GitLab answered no branches, where it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// GitLab token exchange / refresh response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitlabTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

/// A GitLab repository in Oxploy's repository picker.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GitlabRepositoryItem {
    /// Project path including its namespace.
    pub path_with_namespace: String,
    /// Project visibility.
    pub visibility: String,
    /// Default branch name.
    pub default_branch: String,
    /// Project description.
    pub description: Option<String>,
    /// HTTP clone URL.
    pub http_url_to_repo: String,
    /// SSH clone URL.
    pub ssh_url_to_repo: String,
}

/// Repositories visible to the configured GitLab accounts.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GitlabRepositoriesResponse {
    /// The repositories that were listed.
    pub repositories: Vec<GitlabRepositoryItem>,
    /// How many repositories there are.
    pub total: usize,
    /// Why nothing could be listed, when a message is needed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
#[utoipa::path(
    get,
    path = "/gitlab/repositories",
    operation_id = "gitlab_list_repositories",
    tag = "gitlab",
    params(ListGitlabReposParams),
    responses((status = OK, body = GitlabRepositoriesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGitlabReposParams>,
    State(state): State<AppState>,
) -> Result<Json<GitlabRepositoriesResponse>, ApiError> {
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
        return Ok(Json(GitlabRepositoriesResponse {
            repositories: Vec::new(),
            total: 0,
            message: Some("No GitLab providers configured".to_owned()),
        }));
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

        // Refreshed first when it is expired or close to be (P10.S03). An
        // account that was never authorized is skipped, as one without a
        // token was.
        let token = match git_token::access_token(
            &state.db,
            git_provider::data_key(&state),
            TokenHost::Gitlab,
            &gitlab_config.gitlab_id,
        )
        .await
        {
            Ok(token) => token,
            Err(TokenError::NotConfigured { .. }) => continue,
            Err(e) => {
                warn!(provider = %prov.name, error = %e, "GitLab token could not be refreshed");
                continue;
            }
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
                    all_repos.push(GitlabRepositoryItem {
                        path_with_namespace: r.path_with_namespace,
                        visibility: r.visibility,
                        default_branch: r.default_branch,
                        description: r.description,
                        http_url_to_repo: r.http_url_to_repo,
                        ssh_url_to_repo: r.ssh_url_to_repo,
                    });
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "GitLab repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(GitlabRepositoriesResponse { repositories: all_repos, total, message: None }))
}

/// List branches for a GitLab project.
///
/// Takes the provider ID from the path and the repository (namespace/project)
/// from the query string. Attempts to use [`oxploy_providers::GitLabClient`]
/// if credentials are available on the provider record.
///
/// `repo` is taken only as the path of a project with its namespace, each of
/// its segments letters, digits, `.`, `-` and `_`: anything else is `400`
/// before the account's token is read, so GitLab is asked nothing (GIT-027).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/gitlab/{id}/branches",
    operation_id = "gitlab_list_branches",
    tag = "gitlab",
    params(("id" = String, Path), ListGitlabBranchesParams),
    responses((status = OK, body = GitlabBranchesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGitlabBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<GitlabBranchesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitlab)
    {
        return Err(ApiError::BadRequest("Provider is not a GitLab provider".to_owned()));
    }

    super::repository_file::repository_of("GitLab", &params.repo)?;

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

    let token = git_provider::usable_token(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitlab,
        &gitlab_config.gitlab_id,
    )
    .await?;

    let client = oxploy_providers::gitlab::GitLabClient::new(&gitlab_config.gitlab_url, &token);

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<GitlabBranchItem> = branches
                .into_iter()
                .map(|b| GitlabBranchItem { name: b.name, commit_sha: b.commit_sha })
                .collect();
            let total = items.len();
            Ok(Json(GitlabBranchesResponse {
                branches: items,
                total,
                provider_id: Some(provider_id),
                repo: Some(params.repo),
                error: None,
            }))
        }
        Err(e) => Ok(Json(GitlabBranchesResponse {
            branches: Vec::new(),
            total: 0,
            provider_id: None,
            repo: None,
            error: Some(e.to_string()),
        })),
    }
}

/// Read a file of a GitLab project (GIT-020).
///
/// `GET /gitlab/{id}/file?repo=group/project&path=docker-compose.yml&branch=main`:
/// the file is read through the provider's GitLab account, at `branch` or
/// else at the default branch of the project. A file that is not there is
/// `404`; the caller may ask only for a provider they may use, as for
/// [`list_branches`].
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/gitlab/{id}/file",
    operation_id = "gitlab_read_file",
    tag = "gitlab",
    params(("id" = String, Path), super::repository_file::ReadFileParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_file(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<super::repository_file::ReadFileParams>,
    State(state): State<AppState>,
) -> Result<Json<super::repository_file::RepositoryFileResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = super::repository_file::provider_of(
        &state,
        &auth,
        &provider_id,
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab,
        "GitLab",
    )
    .await?;
    super::repository_file::read(&state, &provider, &params).await.map(Json)
}

/// Exchange an OAuth authorization code for GitLab access and refresh tokens.
///
/// The code is the one GitLab gave at `redirect_uri`. The request names no
/// account, so every GitLab account with an OAuth application is asked in
/// turn until one exchanges it: a code is bound to the application that
/// issued it. Its tokens are stored with their expiry, and the broken mark
/// comes off its provider. Where GitLab exchanged the code and the tokens
/// were written to no row, because the account was changed meanwhile
/// (GIT-045), the answer is `409` saying that they were not stored and why,
/// and not that GitLab refused the code.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitlab/access-token",
    operation_id = "gitlab_get_access_token",
    tag = "gitlab",
    request_body = GitlabTokenExchangeRequest,
    responses((status = OK, body = GitlabTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GitlabTokenExchangeRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let exchanged = git_provider::exchange_code(
        &state.db,
        &auth,
        git_provider::data_key(&state),
        TokenHost::Gitlab,
        &body.code,
        &body.redirect_uri,
    )
    .await?;
    match exchanged {
        CodeExchange::Exchanged => Ok(Json(GitlabTokenResponse {
            status: "ok".to_owned(),
            message: "GitLab access token obtained and stored".to_owned(),
        })),
        CodeExchange::NoApplication => Err(ApiError::NotFound(
            "No GitLab provider has an OAuth application: store its application id and secret first".to_owned(),
        )),
        CodeExchange::NotStored(reason) => Err(ApiError::Conflict(format!(
            "GitLab exchanged the code, but its tokens were not stored: {reason}"
        ))),
        CodeExchange::Refused(reason) => {
            Err(ApiError::Upstream(format!("GitLab did not exchange the code: {reason}")))
        }
    }
}

/// Refresh the GitLab tokens of the account whose stored refresh token is the
/// one sent (P10.S03).
///
/// The refresh waits for one already on its way, so a refresh token that is
/// good for one use is not spent twice. When GitLab gives no new token the
/// provider is marked broken and the members are told once.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitlab/refresh-token",
    operation_id = "gitlab_refresh_token",
    tag = "gitlab",
    request_body = GitlabTokenRefreshRequest,
    responses((status = OK, body = GitlabTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GitlabTokenRefreshRequest>,
) -> Result<Json<GitlabTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let account_id = git_token::account_of_refresh_token(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitlab,
        &body.refresh_token,
    )
    .await
    .map_err(git_provider::token_error)?
    .ok_or_else(|| {
        ApiError::NotFound(
            "No GitLab provider stores this refresh token: an earlier refresh replaced it, or \
                 it belongs to none"
                .to_owned(),
        )
    })?;
    git_provider::require_account_use(
        &state.db,
        &auth,
        git_provider::provider_type_of(TokenHost::Gitlab),
        Some(&account_id),
    )
    .await?;
    match git_token::refresh_now(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitlab,
        &account_id,
    )
    .await
    {
        Ok(()) => Ok(Json(GitlabTokenResponse {
            status: "ok".to_owned(),
            message: "GitLab access token refreshed".to_owned(),
        })),
        Err(error) => Err(git_provider::token_error(error)),
    }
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
    // The token is refreshed first when it is expired or close to be, and a
    // host that gives no new one is the result of the test (P10.S03).
    let token = match git_token::access_token(
        &state.db,
        git_provider::data_key(state),
        TokenHost::Gitlab,
        &config.gitlab_id,
    )
    .await
    {
        Ok(token) => token,
        Err(TokenError::NotConfigured { .. }) => {
            return Ok(GitProviderTestResponse::not_configured(
                provider,
                "The provider's GitLab account has no access token: authorize it with GitLab first",
            ));
        }
        Err(TokenError::Refresh { source, .. }) => {
            return Ok(GitProviderTestResponse::broken(provider, "GitLab", &source.to_string()));
        }
        Err(error) => return Err(git_provider::token_error(error)),
    };
    let client = oxploy_providers::gitlab::GitLabClient::new(&config.gitlab_url, &token);
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle incoming GitLab webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). A push is authenticated by the manual secret
/// of the applications it names, those that name no connected GitLab
/// account: the `X-Gitlab-Token` header must be the secret of an
/// application (GIT-014, [`super::manual_webhook`]), and a token that is
/// none of theirs is `401` with no deploy. Where no application it names
/// keeps one, the endpoint FAILS CLOSED (decider round 6 stopgap): it
/// returns 503 unless `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true` explicitly opts
/// back into warn-and-accept (a warning is logged whenever the opt-in is
/// active). The endpoint honors ping events, `[skip ci]` commit messages,
/// and watch-path gating.
///
/// The delivery is recorded with what this answered
/// ([`super::webhook_delivery`], GIT-019), a refused one as well.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitlab/webhook",
    operation_id = "gitlab_gitlab_webhook",
    tag = "gitlab",
    responses((status = OK, body = Object)),
)]
pub async fn gitlab_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming = super::webhook_delivery::Incoming::read(
        super::manual_webhook::ManualWebhookHost::Gitlab,
        &headers,
        &body,
    );
    let answer = gitlab_webhook_received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

/// Carry a GitLab webhook out, as [`gitlab_webhook`] does without recording.
async fn gitlab_webhook_received(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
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
        match oxploy_providers::gitlab::GitLabClient::parse_webhook_payload(headers, body, None) {
            Ok(event) => event,
            Err(e) => {
                return Err(super::git_provider::unsigned_or(
                    "GitLab",
                    ApiError::BadRequest(format!("Invalid GitLab webhook: {e}")),
                ));
            }
        };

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

    // The host the push came from (GIT-052), which an application's clone has
    // to go to. A push signed with the manual secret of an application that
    // names no connected account deploys that application (GIT-014).
    let instance = super::git_provider::push_host(
        super::manual_webhook::ManualWebhookHost::Gitlab,
        &event.raw_body,
    );
    let push = super::manual_webhook::Push {
        owner: Some(payload_owner),
        repository: payload_repo,
        branch,
        instance: instance.as_deref(),
    };
    // A push signed with the secret of the account an application names
    // deploys that application (GIT-076); one naming an account
    // application and signed with none of its secrets is refused below,
    // after the manual secrets had their chance.
    let account_refused = match super::manual_webhook::deliver_account(
        state,
        super::manual_webhook::ManualWebhookHost::Gitlab,
        headers,
        body,
        push,
        &commit_message,
        &changed_files,
    )
    .await
    {
        Ok(super::manual_webhook::Delivered::Answer(answer)) => return answer,
        Ok(super::manual_webhook::Delivered::Unsigned) => None,
        Err(error) => Some(error),
    };
    let delivered = super::manual_webhook::deliver(
        state,
        super::manual_webhook::ManualWebhookHost::Gitlab,
        headers,
        body,
        push,
        &commit_message,
        Some(&changed_files),
    )
    .await?;
    if let super::manual_webhook::Delivered::Answer(answer) = delivered {
        return answer;
    }
    if let Some(error) = account_refused {
        return Err(error);
    }
    // Fail-closed stopgap: no manual secret is set for this repository.
    if !super::git_provider::webhook_unsigned_allowed() {
        return Err(super::git_provider::webhook_unsigned_rejected("GitLab"));
    }

    let triggered = super::git_provider::spawn_matching_deploys(
        state,
        "GitLab",
        super::manual_webhook::ManualWebhookHost::Gitlab,
        &push,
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
