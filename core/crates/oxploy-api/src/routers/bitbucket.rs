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
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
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
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListBitbucketBranchesParams {
    /// Bitbucket repository slug (workspace/repo-slug), each of letters,
    /// digits, `.`, `-` and `_`.
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Bitbucket access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BitbucketTokenExchangeRequest {
    /// The authorization code received from Bitbucket OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Bitbucket access token.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BitbucketBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// The branches of a Bitbucket repository, or why Bitbucket answered none.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BitbucketBranchesResponse {
    /// The branches of the repository.
    pub branches: Vec<BitbucketBranchItem>,
    /// How many branches the repository has.
    pub total: usize,
    /// The Bitbucket provider the branches were read through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The repository, in `workspace/repo-slug` form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Why Bitbucket answered no branches, where it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Bitbucket token exchange / refresh response.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BitbucketTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

/// One clone link of a Bitbucket repository.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct BitbucketCloneLink {
    /// Link name, such as `https` or `ssh`.
    pub name: String,
    /// The URL.
    pub href: String,
}

/// A Bitbucket repository in Oxploy's repository picker.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct BitbucketRepositoryItem {
    /// Workspace and repository slug.
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// Main branch name.
    pub main_branch: String,
    /// Repository description.
    pub description: Option<String>,
    /// Clone links the repository offers.
    pub clone_links: Vec<BitbucketCloneLink>,
}

/// Repositories visible to the configured Bitbucket accounts.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct BitbucketRepositoriesResponse {
    /// The repositories that were listed.
    pub repositories: Vec<BitbucketRepositoryItem>,
    /// How many repositories there are.
    pub total: usize,
    /// Why nothing could be listed, when a message is needed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
#[utoipa::path(
    get,
    path = "/bitbucket/repositories",
    operation_id = "bitbucket_list_repositories",
    tag = "bitbucket",
    params(ListBitbucketReposParams),
    responses((status = OK, body = BitbucketRepositoriesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListBitbucketReposParams>,
    State(state): State<AppState>,
) -> Result<Json<BitbucketRepositoriesResponse>, ApiError> {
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
        return Ok(Json(BitbucketRepositoriesResponse {
            repositories: Vec::new(),
            total: 0,
            message: Some("No Bitbucket providers configured".to_owned()),
        }));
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

        // The API token and the app password are read back under the data key
        // (P10.S06); the API token is preferred over the app password
        // (notifications-git task 9).
        let client = match super::git_provider_account::bitbucket_credentials(
            state.encryption_key.as_deref(),
            &bb_config,
        ) {
            Ok(credentials) => match credentials.client() {
                Some(client) => client,
                None => continue,
            },
            Err(e) => {
                tracing::warn!(
                    provider = %prov.name,
                    error = %git_provider::detail_of(&e),
                    "the Bitbucket credentials of an account cannot be read"
                );
                continue;
            }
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
                    all_repos.push(BitbucketRepositoryItem {
                        full_name: r.full_name,
                        private: r.private,
                        main_branch: r.main_branch,
                        description: r.description,
                        clone_links: r
                            .clone_links
                            .into_iter()
                            .map(|link| BitbucketCloneLink { name: link.name, href: link.href })
                            .collect(),
                    });
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Bitbucket repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(BitbucketRepositoriesResponse { repositories: all_repos, total, message: None }))
}

/// List branches for a Bitbucket repository.
///
/// Takes the provider ID from the path and the repository (workspace/repo-slug)
/// from the query string. Attempts to use [`oxploy_providers::BitbucketClient`]
/// if credentials are available on the provider record.
///
/// `repo` is taken only as a workspace and a repository slug, each of letters,
/// digits, `.`, `-` and `_`: anything else is `400` before the account's
/// credentials are read, so Bitbucket is asked nothing (GIT-027).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/bitbucket/{id}/branches",
    operation_id = "bitbucket_list_branches",
    tag = "bitbucket",
    params(("id" = String, Path), ListBitbucketBranchesParams),
    responses((status = OK, body = BitbucketBranchesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListBitbucketBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<BitbucketBranchesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
    ) {
        return Err(ApiError::BadRequest("Provider is not a Bitbucket provider".to_owned()));
    }

    super::repository_file::repository_of("Bitbucket", &params.repo)?;

    let bb_config = oxploy_infra::db::entities::bitbucket::Entity::find()
        .filter(
            oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                .eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Bitbucket config not found for this provider".into()))?;

    // The API token and the app password are read back under the data key
    // (P10.S06).
    let client = super::git_provider_account::bitbucket_credentials(
        state.encryption_key.as_deref(),
        &bb_config,
    )?
    .client()
    .ok_or_else(|| {
        ApiError::BadRequest(
            "the provider's Bitbucket account has neither an API token nor a username with an \
             app password"
                .to_owned(),
        )
    })?;

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<BitbucketBranchItem> = branches
                .into_iter()
                .map(|b| BitbucketBranchItem { name: b.name, commit_sha: b.commit_sha })
                .collect();
            let total = items.len();
            Ok(Json(BitbucketBranchesResponse {
                branches: items,
                total,
                provider_id: Some(provider_id),
                repo: Some(params.repo),
                error: None,
            }))
        }
        Err(e) => Ok(Json(BitbucketBranchesResponse {
            branches: Vec::new(),
            total: 0,
            provider_id: None,
            repo: None,
            error: Some(e.to_string()),
        })),
    }
}

/// Read a file of a Bitbucket repository (GIT-020).
///
/// `GET /bitbucket/{id}/file?repo=workspace/repo&path=docker-compose.yml&branch=main`:
/// the file is read through the provider's Bitbucket account, at `branch` or
/// else at the main branch of the repository. A file that is not there is
/// `404`; the caller may ask only for a provider they may use, as for
/// [`list_branches`].
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/bitbucket/{id}/file",
    operation_id = "bitbucket_read_file",
    tag = "bitbucket",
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
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket,
        "Bitbucket",
    )
    .await?;
    super::repository_file::read(&state, &provider, &params).await.map(Json)
}

/// Not built: Bitbucket Cloud accounts here authenticate with an API token or
/// an app password, and no OAuth code is exchanged (P10.S03, GIT-012).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/bitbucket/access-token",
    operation_id = "bitbucket_get_access_token",
    tag = "bitbucket",
    request_body = BitbucketTokenExchangeRequest,
    responses((status = OK, body = BitbucketTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_access_token(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<BitbucketTokenExchangeRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    Err(ApiError::NotImplemented(
        "Bitbucket providers are not authorized with an OAuth code: store an API token, or a \
         username with an app password, on the provider instead"
            .to_owned(),
    ))
}

/// Not built: Bitbucket Cloud API tokens and app passwords do not expire, so
/// there is no refresh (P10.S03, GIT-012).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/bitbucket/refresh-token",
    operation_id = "bitbucket_refresh_token",
    tag = "bitbucket",
    request_body = BitbucketTokenRefreshRequest,
    responses((status = OK, body = BitbucketTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_token(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<BitbucketTokenRefreshRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    Err(ApiError::NotImplemented(
        "Bitbucket API tokens and app passwords do not expire and are not refreshed: store a new \
         one on the provider when the old one stops working"
            .to_owned(),
    ))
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
    // The API token and the app password are read back under the data key
    // (P10.S06).
    let client = match super::git_provider_account::bitbucket_credentials(
        state.encryption_key.as_deref(),
        &config,
    ) {
        Ok(credentials) => credentials.client(),
        // What the test proves is the account: a credential that cannot be
        // read back is why it fails, and the test is still answered.
        Err(error) => {
            return Ok(GitProviderTestResponse::not_configured(
                provider,
                &git_provider::detail_of(&error),
            ));
        }
    };
    let Some(client) = client else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider's Bitbucket account has neither an API token nor a username with an app password",
        ));
    };
    let app_password = client.uses_app_password();
    let mut response = match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    };
    // An app password still works; Bitbucket Cloud is replacing them with
    // API tokens (P10.S03, GIT-012).
    if app_password {
        response.warning = Some(oxploy_providers::APP_PASSWORD_DEPRECATION.to_owned());
    }
    Ok(response)
}

/// Handle incoming Bitbucket webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate;
/// notifications-git task 2). A push is authenticated by the manual secret
/// of the applications it names, those that name no connected Bitbucket
/// account: the `X-Hub-Signature` header must be the HMAC of the body under
/// the secret of an application, with SHA-1 or SHA-256 as its prefix says
/// (GIT-014, [`super::manual_webhook`]), and one that is none of theirs is
/// `401` with no deploy. Where no application it names keeps one, the
/// endpoint FAILS CLOSED (decider round 6 stopgap): it returns 503 unless
/// `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true` explicitly opts back into
/// warn-and-accept (a warning is logged whenever the opt-in is active).
/// `[skip ci]` commit messages and watch-path gating are honored.
///
/// The delivery is recorded with what this answered
/// ([`super::webhook_delivery`], GIT-019), a refused one as well.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/bitbucket/webhook",
    operation_id = "bitbucket_bitbucket_webhook",
    tag = "bitbucket",
    responses((status = OK, body = Object)),
)]
pub async fn bitbucket_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming = super::webhook_delivery::Incoming::read(
        super::manual_webhook::ManualWebhookHost::Bitbucket,
        &headers,
        &body,
    );
    let answer = bitbucket_webhook_received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

/// Carry a Bitbucket webhook out, as [`bitbucket_webhook`] does without
/// recording.
async fn bitbucket_webhook_received(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
    let event = match oxploy_providers::bitbucket::BitbucketClient::parse_webhook_payload(
        headers, body, None,
    ) {
        Ok(event) => event,
        Err(e) => {
            return Err(super::git_provider::unsigned_or(
                "Bitbucket",
                ApiError::BadRequest(format!("Invalid Bitbucket webhook: {e}")),
            ));
        }
    };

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
    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }
    if full_name.split_once('/').is_none() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    }

    let changes = oxploy_providers::webhook::bitbucket_branch_changes(&event.raw_body);
    if changes.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "The push moved no branch",
        })));
    }
    let mut answers = Vec::with_capacity(changes.len());
    for change in &changes {
        answers.push(deploy_branch_change(state, headers, body, &event, change).await);
    }
    merged_answer(answers)
}

fn merged_answer(
    mut answers: Vec<Result<Json<serde_json::Value>, ApiError>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if answers.len() == 1
        && let Some(only) = answers.pop()
    {
        return only;
    }
    let mut triggered = Vec::new();
    let mut accepted = false;
    let mut first_error = None;
    for answer in answers {
        match answer {
            Ok(Json(value)) => {
                accepted = true;
                if let Some(apps) = value["triggered_applications"].as_array() {
                    triggered.extend(apps.iter().cloned());
                }
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) if !accepted => Err(error),
        _ => Ok(Json(serde_json::json!({
            "status": if triggered.is_empty() { "ignored" } else { "triggered" },
            "count": triggered.len(),
            "triggered_applications": triggered,
        }))),
    }
}

async fn deploy_branch_change(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
    event: &oxploy_providers::webhook::WebhookEvent,
    change: &oxploy_providers::webhook::BranchChange,
) -> Result<Json<serde_json::Value>, ApiError> {
    let full_name = &event.repository;
    let branch = change.branch.as_str();
    let (payload_owner, payload_repo) = full_name.split_once('/').unwrap_or_default();
    // Skip-ci keyword gate (task 2).
    let commit_message = change.message.clone();
    if oxploy_providers::webhook::has_skip_keyword(&commit_message) {
        return Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
        })));
    }

    // Watch-path gating (task 3).
    let changed_files = change.files.clone();

    // The host the push came from (GIT-052), which an application's clone has
    // to go to. A push signed with the manual secret of an application that
    // names no connected account deploys that application (GIT-014).
    let instance = super::git_provider::push_host(
        super::manual_webhook::ManualWebhookHost::Bitbucket,
        &event.raw_body,
    );
    let push = super::manual_webhook::Push {
        owner: Some(payload_owner),
        repository: payload_repo,
        branch,
        instance: instance.as_deref(),
    };
    let delivered = super::manual_webhook::deliver(
        state,
        super::manual_webhook::ManualWebhookHost::Bitbucket,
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
    // Fail-closed stopgap: no manual secret is set for this repository.
    if !super::git_provider::webhook_unsigned_allowed() {
        return Err(super::git_provider::webhook_unsigned_rejected("Bitbucket"));
    }

    let triggered = super::git_provider::spawn_matching_deploys(
        state,
        "Bitbucket",
        super::manual_webhook::ManualWebhookHost::Bitbucket,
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
