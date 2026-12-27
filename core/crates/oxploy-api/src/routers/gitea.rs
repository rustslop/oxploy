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

/// Query parameters for listing Gitea repositories.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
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
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListGiteaBranchesParams {
    /// Gitea repository full name (owner/repo), each of letters, digits, `.`,
    /// `-` and `_`.
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Gitea access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GiteaTokenExchangeRequest {
    /// The authorization code received from Gitea OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Gitea access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GiteaBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// The branches of a Gitea repository, or why Gitea answered none.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GiteaBranchesResponse {
    /// The branches of the repository.
    pub branches: Vec<GiteaBranchItem>,
    /// How many branches the repository has.
    pub total: usize,
    /// The Gitea provider the branches were read through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The repository, in `owner/repo` form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Why Gitea answered no branches, where it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Gitea token exchange / refresh response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GiteaTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

/// A Gitea repository in Oxploy's repository picker.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GiteaRepositoryItem {
    /// Owner and repository name.
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// Default branch name.
    pub default_branch: String,
    /// Repository description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub clone_url: String,
    /// SSH clone URL.
    pub ssh_url: String,
}

/// Repositories visible to the configured Gitea accounts.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GiteaRepositoriesResponse {
    /// The repositories that were listed.
    pub repositories: Vec<GiteaRepositoryItem>,
    /// How many repositories there are.
    pub total: usize,
    /// Why nothing could be listed, when a message is needed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
#[utoipa::path(
    get,
    path = "/gitea/repositories",
    operation_id = "gitea_list_repositories",
    tag = "gitea",
    params(ListGiteaReposParams),
    responses((status = OK, body = GiteaRepositoriesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGiteaReposParams>,
    State(state): State<AppState>,
) -> Result<Json<GiteaRepositoriesResponse>, ApiError> {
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
        return Ok(Json(GiteaRepositoriesResponse {
            repositories: Vec::new(),
            total: 0,
            message: Some("No Gitea providers configured".to_owned()),
        }));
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

        // Refreshed first when it is expired or close to be (P10.S03). An
        // account that was never authorized is skipped, as one without a
        // token was.
        let token = match git_token::access_token(
            &state.db,
            git_provider::data_key(&state),
            TokenHost::Gitea,
            &gitea_config.gitea_id,
        )
        .await
        {
            Ok(token) => token,
            Err(TokenError::NotConfigured { .. }) => continue,
            Err(e) => {
                warn!(provider = %prov.name, error = %e, "Gitea token could not be refreshed");
                continue;
            }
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
                    all_repos.push(GiteaRepositoryItem {
                        full_name: r.full_name,
                        private: r.private,
                        default_branch: r.default_branch,
                        description: r.description,
                        clone_url: r.clone_url,
                        ssh_url: r.ssh_url,
                    });
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Gitea repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(GiteaRepositoriesResponse { repositories: all_repos, total, message: None }))
}

/// List branches for a Gitea repository.
///
/// Takes the provider ID from the path and the repository (owner/repo)
/// from the query string. Attempts to use [`oxploy_providers::GiteaClient`]
/// if credentials are available on the provider record.
///
/// `repo` is taken only as an owner and a repository name, each of letters,
/// digits, `.`, `-` and `_`: anything else is `400` before the account's token
/// is read, so Gitea is asked nothing (GIT-027).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/gitea/{id}/branches",
    operation_id = "gitea_list_branches",
    tag = "gitea",
    params(("id" = String, Path), ListGiteaBranchesParams),
    responses((status = OK, body = GiteaBranchesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGiteaBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<GiteaBranchesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
    {
        return Err(ApiError::BadRequest("Provider is not a Gitea provider".to_owned()));
    }

    let segments = super::repository_file::repository_of("Gitea", &params.repo)?;

    let gitea_config = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Gitea config not found for this provider".into()))?;

    let token = git_provider::usable_token(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitea,
        &gitea_config.gitea_id,
    )
    .await?;

    let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

    match client.list_branches(segments[0], segments[1]).await {
        Ok(branches) => {
            let items: Vec<GiteaBranchItem> = branches
                .into_iter()
                .map(|b| GiteaBranchItem { name: b.name, commit_sha: b.commit_sha })
                .collect();
            let total = items.len();
            Ok(Json(GiteaBranchesResponse {
                branches: items,
                total,
                provider_id: Some(provider_id),
                repo: Some(params.repo),
                error: None,
            }))
        }
        Err(e) => Ok(Json(GiteaBranchesResponse {
            branches: Vec::new(),
            total: 0,
            provider_id: None,
            repo: None,
            error: Some(e.to_string()),
        })),
    }
}

/// Read a file of a Gitea repository (GIT-020).
///
/// `GET /gitea/{id}/file?repo=owner/repo&path=docker-compose.yml&branch=main`:
/// the file is read through the provider's Gitea account, at `branch` or
/// else at the default branch of the repository. A file that is not there is
/// `404`; the caller may ask only for a provider they may use, as for
/// [`list_branches`].
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/gitea/{id}/file",
    operation_id = "gitea_read_file",
    tag = "gitea",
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
        oxploy_infra::db::entities::enums::GitProviderType::Gitea,
        "Gitea",
    )
    .await?;
    super::repository_file::read(&state, &provider, &params).await.map(Json)
}

/// Exchange an OAuth authorization code for Gitea access and refresh tokens.
///
/// The code is the one Gitea gave at `redirect_uri`. The request names no
/// account, so every Gitea account with an OAuth application is asked in
/// turn until one exchanges it: a code is bound to the application that
/// issued it. Its tokens are stored with their expiry, and the broken mark
/// comes off its provider. Where Gitea exchanged the code and the tokens
/// were written to no row, because the account was changed meanwhile
/// (GIT-045), the answer is `409` saying that they were not stored and why,
/// and not that Gitea refused the code.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitea/access-token",
    operation_id = "gitea_get_access_token",
    tag = "gitea",
    request_body = GiteaTokenExchangeRequest,
    responses((status = OK, body = GiteaTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GiteaTokenExchangeRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let exchanged = git_provider::exchange_code(
        &state.db,
        &auth,
        git_provider::data_key(&state),
        TokenHost::Gitea,
        &body.code,
        &body.redirect_uri,
    )
    .await?;
    match exchanged {
        CodeExchange::Exchanged => Ok(Json(GiteaTokenResponse {
            status: "ok".to_owned(),
            message: "Gitea access token obtained and stored".to_owned(),
        })),
        CodeExchange::NoApplication => Err(ApiError::NotFound(
            "No Gitea provider has an OAuth application: store its client id and secret first"
                .to_owned(),
        )),
        CodeExchange::NotStored(reason) => Err(ApiError::Conflict(format!(
            "Gitea exchanged the code, but its tokens were not stored: {reason}"
        ))),
        CodeExchange::Refused(reason) => {
            Err(ApiError::Upstream(format!("Gitea did not exchange the code: {reason}")))
        }
    }
}

/// Refresh the Gitea tokens of the account whose stored refresh token is the
/// one sent (P10.S03).
///
/// The refresh waits for one already on its way, so a refresh token that is
/// good for one use is not spent twice. When Gitea gives no new token the
/// provider is marked broken and the members are told once.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitea/refresh-token",
    operation_id = "gitea_refresh_token",
    tag = "gitea",
    request_body = GiteaTokenRefreshRequest,
    responses((status = OK, body = GiteaTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GiteaTokenRefreshRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let account_id = git_token::account_of_refresh_token(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitea,
        &body.refresh_token,
    )
    .await
    .map_err(git_provider::token_error)?
    .ok_or_else(|| {
        ApiError::NotFound(
            "No Gitea provider stores this refresh token: an earlier refresh replaced it, or \
                 it belongs to none"
                .to_owned(),
        )
    })?;
    git_provider::require_account_use(
        &state.db,
        &auth,
        git_provider::provider_type_of(TokenHost::Gitea),
        Some(&account_id),
    )
    .await?;
    match git_token::refresh_now(
        &state.db,
        git_provider::data_key(&state),
        TokenHost::Gitea,
        &account_id,
    )
    .await
    {
        Ok(()) => Ok(Json(GiteaTokenResponse {
            status: "ok".to_owned(),
            message: "Gitea access token refreshed".to_owned(),
        })),
        Err(error) => Err(git_provider::token_error(error)),
    }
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
    // The token is refreshed first when it is expired or close to be, and a
    // host that gives no new one is the result of the test (P10.S03).
    let token = match git_token::access_token(
        &state.db,
        git_provider::data_key(state),
        TokenHost::Gitea,
        &config.gitea_id,
    )
    .await
    {
        Ok(token) => token,
        Err(TokenError::NotConfigured { .. }) => {
            return Ok(GitProviderTestResponse::not_configured(
                provider,
                "The provider's Gitea account has no access token: authorize it with Gitea first",
            ));
        }
        Err(TokenError::Refresh { source, .. }) => {
            return Ok(GitProviderTestResponse::broken(provider, "Gitea", &source.to_string()));
        }
        Err(error) => return Err(git_provider::token_error(error)),
    };
    let client = oxploy_providers::gitea::GiteaClient::new(&config.gitea_url, &token);
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle incoming Gitea webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). A push is authenticated by the manual secret
/// of the applications it names, those that name no connected Gitea
/// account: the `X-Gitea-Signature` header must be the HMAC of the body
/// under the secret of an application (GIT-014, [`super::manual_webhook`]),
/// and one that is none of theirs is `401` with no deploy. Where no
/// application it names keeps one, the endpoint FAILS CLOSED (decider
/// round 6 stopgap): it returns 503 unless `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true`
/// explicitly opts back into warn-and-accept (a warning is logged whenever
/// the opt-in is active). Ping events, `[skip ci]` commit messages, and
/// watch-path gating are honored.
///
/// The delivery is recorded with what this answered
/// ([`super::webhook_delivery`], GIT-019), a refused one as well.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/gitea/webhook",
    operation_id = "gitea_gitea_webhook",
    tag = "gitea",
    responses((status = OK, body = Object)),
)]
pub async fn gitea_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming = super::webhook_delivery::Incoming::read(
        super::manual_webhook::ManualWebhookHost::Gitea,
        &headers,
        &body,
    );
    let answer = gitea_webhook_received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

/// Carry a Gitea webhook out, as [`gitea_webhook`] does without recording.
async fn gitea_webhook_received(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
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

    let event =
        match oxploy_providers::gitea::GiteaClient::parse_webhook_payload(headers, body, None) {
            Ok(event) => event,
            Err(e) => {
                return Err(super::git_provider::unsigned_or(
                    "Gitea",
                    ApiError::BadRequest(format!("Invalid Gitea webhook: {e}")),
                ));
            }
        };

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

    // The host the push came from (GIT-052), which an application's clone has
    // to go to. A push signed with the manual secret of an application that
    // names no connected account deploys that application (GIT-014).
    let instance = super::git_provider::push_host(
        super::manual_webhook::ManualWebhookHost::Gitea,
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
        super::manual_webhook::ManualWebhookHost::Gitea,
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
        super::manual_webhook::ManualWebhookHost::Gitea,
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
        return Err(super::git_provider::webhook_unsigned_rejected("Gitea"));
    }

    let triggered = super::git_provider::spawn_matching_deploys(
        state,
        "Gitea",
        super::manual_webhook::ManualWebhookHost::Gitea,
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
