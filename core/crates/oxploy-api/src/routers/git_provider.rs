//! Git provider configuration endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_jobs::git_token::{self, ExchangeError, SecretKey, TokenHost};
use oxploy_providers::token_refresh::TokenError;
use oxploy_providers::{ConnectionFailure, Refusal};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

/// Response for git provider resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub organization_id: String,
    pub user_id: String,
    pub shared_with_organization: bool,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken_at: Option<String>,
}

impl From<GitProviderModel> for GitProviderResponse {
    fn from(m: GitProviderModel) -> Self {
        Self {
            id: m.git_provider_id,
            name: m.name,
            provider_type: format!("{:?}", m.provider_type).to_lowercase(),
            organization_id: m.organization_id,
            user_id: m.user_id,
            shared_with_organization: m.shared_with_organization,
            created_at: m.created_at,
            broken_reason: m.broken_reason,
            broken_at: m.broken_at,
        }
    }
}

/// The data key of the state, as the token functions of
/// [`oxploy_jobs::git_token`] take it: the secret of an account's OAuth
/// application, which the account routes store encrypted (P10.S06), is read
/// back with it, and the account's access and refresh tokens are sealed and
/// opened with it (P15.S03).
pub(crate) fn data_key(state: &AppState) -> SecretKey<'_> {
    state.encryption_key.as_deref().map(Vec::as_slice)
}

/// The access token of a GitLab or Gitea account, refreshed first when it is
/// expired or close to be (P10.S03). `key` is [`data_key`].
///
/// # Errors
///
/// [`ApiError::BadRequest`] when the account holds no token,
/// [`ApiError::Upstream`] when the token expired and its host gave no new one,
/// the provider then being marked broken, and [`ApiError::Internal`] when the
/// account could not be read or written.
pub(crate) async fn usable_token(
    db: &sea_orm::DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    account_id: &str,
) -> Result<String, ApiError> {
    git_token::access_token(db, key, host, account_id).await.map_err(token_error)
}

/// How a route answers that an account gave no token.
pub(crate) fn token_error(error: TokenError) -> ApiError {
    match error {
        TokenError::NotConfigured { provider } => ApiError::BadRequest(format!(
            "the {provider} account has no token: authorize it with {provider} first"
        )),
        TokenError::Refresh { provider, source, .. } => ApiError::Upstream(format!(
            "the token of the {provider} account could not be refreshed, and its provider is \
             marked broken: {source}. Authorize the provider with {provider} again."
        )),
        TokenError::Store { provider } => ApiError::Internal(format!(
            "the tokens of the {provider} account could not be read or stored"
        )),
    }
}

/// What asking the accounts of a host to exchange a code came to.
pub(crate) enum CodeExchange {
    /// An account exchanged the code and stored its tokens.
    Exchanged,
    /// No account of the host has an OAuth application.
    NoApplication,
    /// An account exchanged the code, and its tokens were written to no row
    /// (GIT-045). Why is kept, in the words of the error `oxploy-jobs`
    /// answers.
    NotStored(String),
    /// Every account with an OAuth application was refused. Why the last one
    /// was is kept.
    Refused(String),
}

/// Ask every account of a host that has an OAuth application to exchange
/// `code`, until one does. The request names no account, and a code is bound
/// to the application that issued it, so the others refuse it.
///
/// An account that exchanged the code and did not store its tokens (GIT-045)
/// ends the asking: the host gave its tokens for that code already, so no
/// other account can, and it is answered as not stored and not as refused by
/// the host. An account that could not be read before its host was asked
/// does not, for another may be the one whose application issued the code.
pub(crate) async fn exchange_code(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    key: SecretKey<'_>,
    host: TokenHost,
    code: &str,
    redirect_uri: &str,
) -> Result<CodeExchange, ApiError> {
    let mut accounts = Vec::new();
    for account_id in git_token::oauth_accounts(db, host).await.map_err(token_error)? {
        match require_account_use(db, auth, provider_type_of(host), Some(&account_id)).await {
            Ok(()) => accounts.push(account_id),
            Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let mut refused = String::new();
    for account_id in &accounts {
        match git_token::exchange_code(db, key, host, account_id, code, redirect_uri).await {
            Ok(()) => return Ok(CodeExchange::Exchanged),
            Err(ExchangeError::NotStored(error)) => {
                warn!(
                    host = host.name(),
                    account = account_id,
                    %error,
                    "the host exchanged the code, but its tokens were not stored"
                );
                return Ok(CodeExchange::NotStored(error.to_string()));
            }
            Err(ExchangeError::Refused(reason)) => {
                warn!(host = host.name(), %reason, "OAuth code was not exchanged");
                refused = reason.to_string();
            }
            Err(ExchangeError::Token(error)) => {
                warn!(host = host.name(), error = %error, "the OAuth account could not be used");
            }
        }
    }
    if accounts.is_empty() {
        return Ok(CodeExchange::NoApplication);
    }
    Ok(CodeExchange::Refused(refused))
}

/// List git providers by organization ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/git-providers",
    operation_id = "git_provider_list_git_providers",
    tag = "git_provider",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<GitProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_git_providers(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GitProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let organization_id = caller_organization(&state.db, &auth).await;
    let mine: Vec<GitProviderResponse> =
        oxploy_infra::db::services::infra::find_all_git_providers(&state.db)
            .await?
            .into_iter()
            .filter(|p| {
                p.organization_id == organization_id
                    && auth.can_access_git_provider(&p.git_provider_id)
            })
            .map(GitProviderResponse::from)
            .collect();
    let total = mine.len();
    Ok(Json(PaginatedResponse::from_slice(mine, &params, total)))
}

/// Request body for creating a git provider.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateGitProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub provider_type: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
    /// Ignored: the provider belongs to the member who asks for it.
    #[garde(skip)]
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Create a new git provider.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/git-providers",
    operation_id = "git_provider_create_git_provider",
    tag = "git_provider",
    request_body = CreateGitProviderRequest,
    responses((status = OK, body = GitProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGitProviderRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;

    let provider_type = match body.provider_type.as_str() {
        "gitlab" => GitProviderType::Gitlab,
        "bitbucket" => GitProviderType::Bitbucket,
        "gitea" => GitProviderType::Gitea,
        "azure" => GitProviderType::Azure,
        _ => GitProviderType::Github,
    };

    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name,
        provider_type,
        organization_id,
        auth.user_id().clone(),
    )
    .await?;

    Ok(Json(GitProviderResponse::from(provider)))
}

/// Request body for updating a git provider (all fields optional;
/// absent fields keep their stored values).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateGitProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(min = 1))]
    pub provider_type: Option<String>,
    #[garde(skip)]
    pub shared_with_organization: Option<bool>,
}

/// The kind of a provider as a request names it, by the word the API writes
/// it with. Any other word is refused, naming the field.
fn kind_of(name: &str) -> Result<GitProviderType, ApiError> {
    match name {
        "github" => Ok(GitProviderType::Github),
        "gitlab" => Ok(GitProviderType::Gitlab),
        "bitbucket" => Ok(GitProviderType::Bitbucket),
        "gitea" => Ok(GitProviderType::Gitea),
        "azure" => Ok(GitProviderType::Azure),
        other => Err(ApiError::Validation {
            fields: [(
                "provider_type".to_owned(),
                vec![format!(
                    "unknown provider_type '{other}' (accepted: github, gitlab, bitbucket, gitea, azure)"
                )],
            )]
            .into(),
        }),
    }
}

/// Update a git provider (DIV-13: the FE edit dialog needs a PATCH surface
/// — previously only create/delete existed, so an incorrect name or type
/// required delete + recreate).
///
/// `PATCH /git-providers/{id}`. A change of the kind is refused with `409`
/// while the provider holds an account, with whichever host (GIT-031), and
/// nothing is written then, neither the name nor the sharing: the account is
/// to be taken away first with `DELETE /{host}/{id}/account`. A request that
/// leaves the kind out, or names the kind the provider has, changes the name
/// and the sharing.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/git-providers/{id}",
    operation_id = "git_provider_update_git_provider",
    tag = "git_provider",
    params(("id" = String, Path)),
    request_body = UpdateGitProviderRequest,
    responses((status = OK, body = GitProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateGitProviderRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    body.validate()?;

    let existing = load_provider(&state.db, &auth, &id).await?;
    // Sharing is the maker's alone, whichever route asks for it (GIT-006).
    if body.shared_with_organization.is_some() {
        require_maker(&auth, &existing)?;
    }
    let kind = body.provider_type.as_deref().map(kind_of).transpose()?;

    // One transaction, and the provider's row is locked first, as to make an
    // account and to delete the provider: whether it holds an account is read
    // under the lock `POST /{host}/{id}/account` holds while it stores one, so
    // no account is stored between the reading and the write.
    use sea_orm::{ActiveModelTrait, EntityTrait, QuerySelect, TransactionTrait};
    let tx = state.db.begin().await?;
    let held = oxploy_infra::db::entities::git_provider::Entity::find_by_id(id.clone())
        .lock_exclusive()
        .one(&tx)
        .await?;
    let Some(held) = held else {
        return Err(ApiError::NotFound(format!("git provider {id} not found")));
    };
    super::git_provider_account::refuse_new_kind(&tx, &held, kind).await?;

    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = held.into();
    if let Some(name) = body.name {
        active.name = sea_orm::Set(name);
    }
    if let Some(kind) = kind {
        active.provider_type = sea_orm::Set(kind);
    }
    if let Some(shared) = body.shared_with_organization {
        active.shared_with_organization = sea_orm::Set(shared);
    }
    let updated = active.update(&tx).await?;
    tx.commit().await?;
    Ok(Json(GitProviderResponse::from(updated)))
}

/// Get a git provider by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/git-providers/{id}",
    operation_id = "git_provider_get_git_provider",
    tag = "git_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = GitProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = load_provider(&state.db, &auth, &id).await?;
    Ok(Json(GitProviderResponse::from(provider)))
}

/// Delete a git provider by ID, with the account it holds (GIT-028).
///
/// `DELETE /git-providers/{id}`. The account of the provider, with whichever
/// of the four hosts, goes with it in the same transaction, so no credential
/// of it outlives the provider: the webhook secret of its GitHub App verifies
/// no webhook from then on. The applications and composes that name the
/// account keep naming it and clone without its credentials, as
/// `DELETE /{host}/{id}/account` leaves them. A provider of another
/// organization answers `404`, as one that does not, as for its `PATCH`.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/git-providers/{id}",
    operation_id = "git_provider_delete_git_provider",
    tag = "git_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::GitProvider)?;
    load_provider(&state.db, &auth, &id).await?;
    use sea_orm::TransactionTrait;
    let tx = state.db.begin().await?;
    let deleted = oxploy_infra::db::services::infra::delete_git_provider(&tx, &id).await?;
    tx.commit().await?;
    let Some(deleted) = deleted else {
        return Err(ApiError::NotFound(format!("git provider {id} not found")));
    };
    tracing::info!(
        provider = %id,
        accounts = deleted.accounts,
        "a git provider was deleted with the accounts it held"
    );
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Sharing and access (P10.S01, GIT-005 and GIT-006)
// ---------------------------------------------------------------------------

/// The organization the caller acts in.
pub(crate) async fn caller_organization(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
) -> String {
    auth.resolve_organization_id(db).await
}

/// Whether the caller may use a provider.
///
/// Using a provider is to act at the Git host with its credentials. The
/// caller may when they made it, when it is shared with the organization, or
/// when they are an admin, who runs the organization. A provider of another
/// organization is never usable.
pub(crate) fn may_use(auth: &AuthUser, provider: &GitProviderModel, organization_id: &str) -> bool {
    provider.organization_id == organization_id
        && auth.can_access_git_provider(&provider.git_provider_id)
        && (auth.is_admin()
            || provider.user_id == auth.user_id()
            || provider.shared_with_organization)
}

pub(crate) const fn provider_type_of(host: TokenHost) -> GitProviderType {
    match host {
        TokenHost::Gitlab => GitProviderType::Gitlab,
        TokenHost::Gitea => GitProviderType::Gitea,
    }
}

async fn provider_of_account(
    db: &sea_orm::DatabaseConnection,
    host: GitProviderType,
    account_id: &str,
) -> Result<Option<String>, ApiError> {
    use oxploy_infra::db::entities::{azure_devops, bitbucket, gitea, github, gitlab};
    use sea_orm::EntityTrait;
    let id = account_id.to_owned();
    Ok(match host {
        GitProviderType::Github => {
            github::Entity::find_by_id(id).one(db).await?.map(|row| row.git_provider_id)
        }
        GitProviderType::Gitlab => {
            gitlab::Entity::find_by_id(id).one(db).await?.map(|row| row.git_provider_id)
        }
        GitProviderType::Bitbucket => {
            bitbucket::Entity::find_by_id(id).one(db).await?.map(|row| row.git_provider_id)
        }
        GitProviderType::Gitea => {
            gitea::Entity::find_by_id(id).one(db).await?.map(|row| row.git_provider_id)
        }
        GitProviderType::Azure => {
            azure_devops::Entity::find_by_id(id).one(db).await?.map(|row| row.git_provider_id)
        }
    })
}

pub(crate) async fn require_account_use(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    host: GitProviderType,
    account_id: Option<&str>,
) -> Result<(), ApiError> {
    let Some(account_id) = account_id.filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    match provider_of_account(db, host, account_id).await? {
        Some(provider_id) => provider_for_use(db, auth, &provider_id).await.map(|_| ()),
        None => Ok(()),
    }
}

/// A git provider by id, as the caller may know it.
///
/// One of another organization answers `404`, the same as one that does not
/// exist, so an id tells nothing about other organizations.
pub(crate) async fn load_provider(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    id: &str,
) -> Result<GitProviderModel, ApiError> {
    let missing = || ApiError::NotFound(format!("git provider {id} not found"));
    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(db, id)
        .await?
        .ok_or_else(missing)?;
    if provider.organization_id != caller_organization(db, auth).await {
        return Err(missing());
    }
    Ok(provider)
}

/// A git provider the caller may use: [`load_provider`] with [`may_use`].
pub(crate) async fn provider_for_use(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    id: &str,
) -> Result<GitProviderModel, ApiError> {
    let provider = load_provider(db, auth, id).await?;
    if !may_use(auth, &provider, &provider.organization_id) {
        return Err(ApiError::Forbidden(
            "you may only use a git provider you made or one shared with your organization"
                .to_owned(),
        ));
    }
    Ok(provider)
}

/// Require that the caller made the provider. Sharing is theirs alone: a
/// shared provider is still their account at the Git host.
fn require_maker(auth: &AuthUser, provider: &GitProviderModel) -> Result<(), ApiError> {
    if provider.user_id == auth.user_id() {
        Ok(())
    } else {
        Err(ApiError::Forbidden("only the member who made a git provider can share it".to_owned()))
    }
}

/// Set whether a provider is shared with its organization, and read it back.
async fn set_shared(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    shared: bool,
) -> Result<GitProviderModel, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};
    oxploy_infra::db::entities::git_provider::Entity::update_many()
        .col_expr(
            oxploy_infra::db::entities::git_provider::Column::SharedWithOrganization,
            Expr::value(shared),
        )
        .filter(oxploy_infra::db::entities::git_provider::Column::GitProviderId.eq(id))
        .exec(db)
        .await?;
    oxploy_infra::db::services::infra::find_git_provider_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))
}

/// Request body of the share toggle.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ToggleShareRequest {
    /// Whether the other members of the organization may use the provider.
    ///
    /// The value is the one wanted, so a request sent twice changes nothing
    /// the second time.
    pub shared_with_organization: bool,
}

/// Share a git provider with its organization, or stop sharing it (GIT-006).
///
/// Only the member who made it can. Those it is shared with may use it, to
/// deploy from its repositories; its credentials are never answered to
/// anyone, them included.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/git-providers/{id}/toggle-share",
    operation_id = "git_provider_toggle_share",
    tag = "git_provider",
    params(("id" = String, Path)),
    request_body = ToggleShareRequest,
    responses((status = OK, body = GitProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_share(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleShareRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    let provider = load_provider(&state.db, &auth, &id).await?;
    require_maker(&auth, &provider)?;
    let updated = set_shared(&state.db, &id, body.shared_with_organization).await?;
    Ok(Json(GitProviderResponse::from(updated)))
}

/// The answer of `POST /git-providers/{id}/test`: what the Git host said
/// when it was asked for its repositories with the credentials stored for
/// the provider.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitProviderTestResponse {
    /// Whether the host answered with the repositories.
    pub ok: bool,
    /// How the test went.
    ///
    /// `ok` when the host did, `not_configured` when the provider holds no
    /// usable credentials, and otherwise the kind of refusal: `expired_token`,
    /// `missing_scope`, `not_found`, `rate_limited`, `rejected`, `unreachable`
    /// or `bad_answer`.
    pub status: String,
    /// The provider tested.
    pub provider_id: String,
    /// The provider tested.
    pub provider_type: String,
    /// What the host said, or what went wrong on the way to it. It never
    /// holds a credential.
    pub message: String,
    /// How many repositories the credentials may read.
    pub repositories_count: Option<usize>,
    /// The scope the host asked for. Only a `missing_scope` answer has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_scope: Option<String>,
    /// Why the provider is marked broken, when it is: its GitLab or Gitea
    /// account has a token that expired and its host gave no new one
    /// (P10.S03). It holds no credential.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    /// What should be changed about the provider though the test did not
    /// fail on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl GitProviderTestResponse {
    pub(crate) fn of(provider: &GitProviderModel) -> Self {
        Self {
            ok: false,
            status: String::new(),
            provider_id: provider.git_provider_id.clone(),
            provider_type: format!("{:?}", provider.provider_type).to_lowercase(),
            message: String::new(),
            repositories_count: None,
            missing_scope: None,
            broken: provider.broken_reason.clone(),
            warning: None,
        }
    }

    /// The access token expired and the host gave no new one (P10.S03).
    pub(crate) fn broken(provider: &GitProviderModel, host: &str, reason: &str) -> Self {
        Self {
            status: "broken".to_owned(),
            message: format!(
                "The access token expired and {host} gave no new one: {reason}. Authorize the \
                 provider with {host} again."
            ),
            broken: Some(reason.to_owned()),
            ..Self::of(provider)
        }
    }

    pub(crate) fn success(provider: &GitProviderModel, repositories: usize) -> Self {
        Self {
            ok: true,
            status: "ok".to_owned(),
            message: if repositories == 1 {
                "Found 1 repository".to_owned()
            } else {
                format!("Found {repositories} repositories")
            },
            repositories_count: Some(repositories),
            ..Self::of(provider)
        }
    }

    pub(crate) fn not_configured(provider: &GitProviderModel, what: &str) -> Self {
        Self { status: "not_configured".to_owned(), message: what.to_owned(), ..Self::of(provider) }
    }

    pub(crate) fn refused(provider: &GitProviderModel, failure: &ConnectionFailure) -> Self {
        let detail = failure.detail.trim_end_matches('.');
        let (message, missing_scope) = match failure.kind {
            Refusal::ExpiredToken => (
                format!(
                    "The host refused the token (401): {detail}. Authorize the provider again."
                ),
                None,
            ),
            Refusal::MissingScope => {
                let scope = failure.scope.clone();
                let message = match &scope {
                    Some(scope) => format!(
                        "The token may not read the repositories (403): {detail}. Authorize the \
                         provider again with the {scope} scope."
                    ),
                    None => format!(
                        "The token may not read the repositories (403): {detail}. Authorize the \
                         provider again with access to its repositories."
                    ),
                };
                (message, scope)
            }
            Refusal::NotFound => {
                (format!("The host knows no such account there (404): {detail}"), None)
            }
            Refusal::RateLimited => {
                (format!("The host asks to wait before asking again (429): {detail}"), None)
            }
            Refusal::Rejected => (format!("The host refused the request: {detail}"), None),
            Refusal::Unreachable => (failure.detail.clone(), None),
            Refusal::BadAnswer => (
                format!("The host answered something other than a list of repositories: {detail}"),
                None,
            ),
        };
        let status = serde_json::to_value(failure.kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "rejected".to_owned());
        Self { status, message, missing_scope, ..Self::of(provider) }
    }
}

/// The reason an [`ApiError`] carries, where it has one.
pub(crate) fn detail_of(error: &ApiError) -> String {
    match error {
        ApiError::BadRequest(d)
        | ApiError::Forbidden(d)
        | ApiError::NotFound(d)
        | ApiError::Internal(d)
        | ApiError::Upstream(d)
        | ApiError::Unavailable(d)
        | ApiError::NotImplemented(d) => d.clone(),
        _ => "the request could not be carried out".to_owned(),
    }
}

/// Test a git provider's connection (GIT-005).
///
/// The host is asked for the repositories the stored credentials may read.
/// The answer is always `200` and says what happened, because the failure of
/// the connection is the result of the test, not of the request: a token
/// that expired, a scope that is missing and which one, a host that cannot
/// be reached.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/git-providers/{id}/test",
    operation_id = "git_provider_test_git_provider",
    tag = "git_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = GitProviderTestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitProviderTestResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;
    let provider = provider_for_use(&state.db, &auth, &id).await?;
    let response = match provider.provider_type {
        GitProviderType::Github => super::github::test_connection(&state, &provider).await?,
        GitProviderType::Gitlab => super::gitlab::test_connection(&state, &provider).await?,
        GitProviderType::Gitea => super::gitea::test_connection(&state, &provider).await?,
        GitProviderType::Bitbucket => super::bitbucket::test_connection(&state, &provider).await?,
        GitProviderType::Azure => super::azure::test_connection(&state, &provider).await?,
    };
    tracing::info!(
        provider_id = %id,
        provider_type = %response.provider_type,
        status = %response.status,
        "git provider connection test"
    );
    Ok(Json(response))
}

// ---------------------------------------------------------------------------
// Shared webhook plumbing (notifications-git tasks 2–3)
// ---------------------------------------------------------------------------

/// Whether `app` is one of the applications of the repository `push` names,
/// on the host the push came from, as [`spawn_matching_deploys`] deploys it on
/// a push to its branch: an application is matched only where its clone goes to
/// that host (GIT-040, GIT-044, GIT-052, GIT-061).
///
/// A `gitlab`, `gitea` or `bitbucket` source reads the columns of its host
/// first, as [`oxploy_jobs::job::HostColumns::of`] reads them for the clone
/// (GIT-030): `gitlab_path_namespace` or `gitlab_owner` with `gitlab_repository`
/// and `gitlab_branch`, `gitea_owner` with `gitea_repository` and `gitea_branch`,
/// and `bitbucket_owner` with `bitbucket_repository_slug` or
/// `bitbucket_repository` and `bitbucket_branch`, where each holds something,
/// and else the shared `owner`, `repository` and `branch`. A `github` source
/// reads the shared three alone. Each of the four is matched by a push of its
/// own host alone, and only where that is the instance its clone goes to: the
/// pages of the account it names (`hosts.pages_of`, GIT-025, GIT-029), which are
/// github.com, gitlab.com or bitbucket.org where it names none
/// ([`pages_on_push_host`]). So a `gitlab` application is deployed by no GitHub
/// push whatever an earlier source left in the shared three, and a push to
/// `acme/api` on github.com deploys no `github` application of `acme/api` whose
/// account is on GitHub Enterprise Server, which is cloned from that server
/// ([`push_host`]).
///
/// A `git` source reads the repository and the branch its clone reads
/// ([`git_source_of_push`], GIT-051), which is the one reading the manual
/// secret of an application goes by: the URL its `custom_git_url` holds where
/// that is not empty and else the one its shared `repository` holds where it is
/// one of its own, by its host as well as its path, and the branch
/// [`oxploy_jobs::deploy::git_clone_branch`] names. It names its host itself
/// and asks `hosts` for none. No other source is matched: a `docker`,
/// `dockerfile` or `drop` source clones no repository, whatever an earlier
/// source left in the shared three.
///
/// `hosts` are the pages of the accounts the applications of the push's host
/// name ([`super::github::SourceHosts::read`]); one that names no account is
/// on the pages `SourceHosts` names without reading any.
pub(crate) fn application_of_push(
    app: &oxploy_infra::db::entities::application::Model,
    host: super::manual_webhook::ManualWebhookHost,
    push: &super::manual_webhook::Push<'_>,
    hosts: &super::github::SourceHosts,
) -> bool {
    use oxploy_infra::db::entities::enums::SourceType;
    match app.source_type {
        SourceType::Git => git_source_of_push(app, push),
        SourceType::Github | SourceType::Gitlab | SourceType::Gitea | SourceType::Bitbucket => {
            let columns = oxploy_jobs::job::HostColumns::of(app);
            host.source_type() == Some(app.source_type)
                && hosts
                    .pages_of(app.into())
                    .is_some_and(|pages| pages_on_push_host(pages, push.instance))
                && columns.owner.as_deref().or(app.owner.as_deref()) == push.owner
                && columns.repository.as_deref().or(app.repository.as_deref())
                    == Some(push.repository)
                && columns.branch.as_deref().or(app.branch.as_deref()) == Some(push.branch)
        }
        _ => false,
    }
}

/// Whether the pages of an application's host, which its clone goes to, stand
/// on the host a push or a pull request came from (GIT-061, GIT-065,
/// [`push_host`]).
///
/// The pages are an `http` or an `https` address, and their host is read as
/// the host of the push is ([`super::preview_deployment::git_url_host_and_path`]):
/// with no difference of case, and with the port where it is not the scheme's
/// own. Pages that name no such host are on no host a push came from, as a
/// `gitea` source naming no account has none
/// ([`super::github::SourceHosts::pages_of`]); and a push that names none
/// matches nothing of the four sources, though only a Soft Serve push does.
///
/// The pages of a GitHub account are asked the same way, to say whether the
/// account is on the host a pull request came from
/// ([`super::github::webhook_account`], GIT-070), or on the host of an
/// application, which is the pages of the GitHub of its account
/// ([`super::github::repository_account`], GIT-073).
pub(crate) fn pages_on_push_host(pages: &str, came_from: Option<&str>) -> bool {
    came_from.is_some_and(|came_from| {
        url::Url::parse(pages)
            .ok()
            .filter(|pages| matches!(pages.scheme(), "http" | "https"))
            .and_then(|pages| {
                let host = pages.host_str()?;
                Some(pages.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
            })
            .is_some_and(|host| came_from.eq_ignore_ascii_case(&host))
    })
}

/// The host a push of `host` came from (GIT-052), which the application the
/// push deploys has to be cloned from: a `git` source has to name it
/// ([`git_source_of_push`]) and the account of a `github`, `gitlab`, `gitea` or
/// `bitbucket` source has to be on it ([`application_of_push`], GIT-061).
///
/// It is the host the payload says its repository stands on
/// ([`push_payload_host`]), and where it says none, the instance every account
/// of the host names by default: `github.com`, `gitlab.com`, `gitea.com` or
/// `bitbucket.org`. A Soft Serve push names no host and has none to fall back
/// on, so `None` is answered for it.
///
/// A GitHub `pull_request` payload is read the same way, and names the host
/// its pull request came from: the applications it queues a preview of, and
/// those whose previews it takes down, are matched by it
/// ([`application_of_pull_request`], [`application_of_repository`], GIT-065).
pub(crate) fn push_host(
    host: super::manual_webhook::ManualWebhookHost,
    payload: &serde_json::Value,
) -> Option<String> {
    let default = match host {
        super::manual_webhook::ManualWebhookHost::Github => "github.com",
        super::manual_webhook::ManualWebhookHost::Gitlab => "gitlab.com",
        super::manual_webhook::ManualWebhookHost::Gitea => "gitea.com",
        super::manual_webhook::ManualWebhookHost::Bitbucket => "bitbucket.org",
        super::manual_webhook::ManualWebhookHost::Azure => "dev.azure.com",
        super::manual_webhook::ManualWebhookHost::SoftServe => return None,
    };
    Some(push_payload_host(payload).unwrap_or_else(|| default.to_owned()))
}

/// The host a push payload says its repository stands on, where it says: the
/// `html_url` of a GitHub or a Gitea payload, and the `homepage` or the
/// `web_url` of a GitLab one. Read as the URL of a `git` source is
/// ([`super::preview_deployment::git_url_host_and_path`]), so that the port of
/// an instance on another one is kept.
fn push_payload_host(payload: &serde_json::Value) -> Option<String> {
    [
        "/repository/html_url",
        "/repository/homepage",
        "/project/web_url",
        "/resource/repository/remoteUrl",
    ]
    .into_iter()
    .filter_map(|pointer| payload.pointer(pointer).and_then(serde_json::Value::as_str))
    .find_map(|url| super::preview_deployment::git_url_host_and_path(url).map(|(host, _)| host))
}

/// Find applications matching a pushed repository/branch and spawn background
/// deploys for each, honoring watch paths
/// (`oxploy_domain::watch_paths::should_deploy_json`, notifications-git task 3).
///
/// An application is matched as the push names the repository and the branch
/// its clone reads, and by the host it came from ([`application_of_push`],
/// GIT-040, GIT-044, GIT-052, GIT-061): for a `github`, `gitlab`, `gitea` or
/// `bitbucket` application, the host is the one the account it names is on,
/// read in one query where an application of the push's host names one.
///
/// Shared by all four git webhook receivers. Returns the app names deployed.
///
/// # Errors
///
/// [`ApiError::Internal`] when the applications or the accounts they name
/// could not be read.
pub(crate) async fn spawn_matching_deploys(
    state: &AppState,
    provider_label: &str,
    host: super::manual_webhook::ManualWebhookHost,
    push: &super::manual_webhook::Push<'_>,
    changed_files: &[String],
) -> Result<Vec<String>, ApiError> {
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let hosts = super::github::SourceHosts::read(
        &state.db,
        apps.iter()
            .filter(|app| host.source_type() == Some(app.source_type))
            .map(super::github::RepositorySource::from),
    )
    .await?;
    let matching: Vec<_> =
        apps.into_iter().filter(|app| application_of_push(app, host, push, &hosts)).collect();
    spawn_deploys_for_apps(state, provider_label, matching, changed_files).await
}

/// Variant for events that carry no branch (e.g. GitHub `registry_package`):
/// deploys every **docker-source** application watching the repository
/// regardless of branch. A GHCR package push only updates a pre-built image,
/// so git-source applications on the same repository must NOT redeploy
/// (judge notifications-git round 12, LOW finding — filter now matches the
/// documented contract).
pub(crate) async fn spawn_matching_deploys_any_branch(
    state: &AppState,
    provider_label: &str,
    owner: &str,
    repo: &str,
) -> Result<Vec<String>, ApiError> {
    use oxploy_infra::db::entities::enums::SourceType;
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            matches!(app.source_type, SourceType::Docker)
                && app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
        })
        .collect();
    spawn_deploys_for_apps(state, provider_label, matching, &[]).await
}

/// Whether unsigned webhooks are explicitly re-enabled via the
/// `OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true` opt-in (decider round 6 stopgap
/// ruling: webhook receivers fail closed when no provider secret is
/// configurable; this env var restores the legacy warn-and-accept behavior).
pub(crate) fn webhook_unsigned_allowed() -> bool {
    let enabled = std::env::var("OXPLOY_WEBHOOK_ALLOW_UNSIGNED")
        .is_ok_and(|v| v.eq_ignore_ascii_case("true"));
    if enabled {
        tracing::warn!(
            "OXPLOY_WEBHOOK_ALLOW_UNSIGNED is active — unsigned git webhooks are accepted \
             (fail-closed stopgap disabled; configure provider webhook secrets to restore \
             verification)"
        );
    }
    enabled
}

/// 503 error for webhook receivers with no configurable secret
/// (gitlab/gitea/bitbucket — no secret columns yet, defer #13).
pub(crate) fn webhook_unsigned_rejected(provider: &str) -> ApiError {
    ApiError::Unavailable(format!(
        "{provider} webhook verification is not configured: no webhook secret is set for this \
         provider (a future migration adds per-provider secret columns). Set \
         OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true to explicitly accept unsigned webhooks."
    ))
}

/// What a receiver that could verify nothing answers: `unsigned` when
/// `OXPLOY_WEBHOOK_ALLOW_UNSIGNED` lets an unsigned webhook through, and the
/// fail-closed `503` naming `provider` otherwise.
pub(crate) fn unsigned_or(provider: &str, unsigned: ApiError) -> ApiError {
    if webhook_unsigned_allowed() { unsigned } else { webhook_unsigned_rejected(provider) }
}

/// Spawn deploys for the given applications with watch-path gating.
///
/// The title of each deploy names the branch its clone reads
/// ([`super::application::application_branch`], GIT-039, GIT-043): the one its
/// `custom_git_branch` holds for a `git` source where that is not empty, the
/// one of the column of its host for a `gitlab`, `gitea` or `bitbucket` source
/// where it holds one, and else the shared `branch`.
pub(crate) async fn spawn_deploys_for_apps(
    state: &AppState,
    provider_label: &str,
    matching: Vec<oxploy_infra::db::entities::application::Model>,
    changed_files: &[String],
) -> Result<Vec<String>, ApiError> {
    let mut triggered = Vec::new();
    for app in matching {
        // Watch-path gating: a push that touches no watched path is skipped.
        if !oxploy_domain::watch_paths::should_deploy_json(&app.watch_paths, changed_files) {
            tracing::info!(
                application_id = %app.application_id,
                "webhook push skipped: no changed file matches watch paths"
            );
            continue;
        }

        let app_name = app.app_name.clone();
        // One transaction per application: its deployment record, the
        // deployments this one supersedes and its jobs are written together, so
        // a job the queue refuses leaves no record behind (JOB-022). An
        // application that deploys to several servers gets one job for each
        // of them, under the one deployment (RUN-025).
        crate::routers::application::enqueue_application_deploy_titled(
            state,
            &app,
            crate::routers::application::DeployStart {
                title: format!(
                    "{provider_label} push to {}",
                    crate::routers::application::application_branch(&app)
                        .as_deref()
                        .unwrap_or("default")
                ),
                log_path: format!("{}/logs/{}/deploy.log", state.config.data_dir, app_name),
                actor: oxploy_jobs::queue::Actor::Webhook(provider_label.to_owned()),
                mark_running: false,
                rollback_id: None,
            },
        )
        .await?;

        triggered.push(app_name);
    }

    Ok(triggered)
}

/// What a pull-request webhook did for the previews of a repository
/// (P05.S06).
#[derive(Debug, Default)]
pub(crate) struct PreviewSpawn {
    /// The subdomains of the previews whose deploy was queued.
    pub previews: Vec<String>,
    /// The applications that got none, each with the reason the pull request
    /// was told.
    pub skipped: Vec<(&'static str, String, String)>,
    /// What is left on the pull request: the preview that started and where it
    /// answers, and each preview that was skipped or blocked.
    pub comments: Vec<String>,
}

impl PreviewSpawn {
    /// What the receiver answers for it. `authenticated_by` names the manual
    /// secret where one signed the webhook (GIT-026).
    pub(crate) fn answered(&self, authenticated_by: Option<&str>) -> Json<serde_json::Value> {
        let status = if self.previews.is_empty() { "skipped" } else { "triggered" };
        let mut answer = serde_json::json!({
            "status": status,
            "previews": self.previews,
            "count": self.previews.len(),
            "skipped": self
                .skipped
                .iter()
                .map(|(reason, application, detail)| serde_json::json!({
                    "reason": reason,
                    "application": application,
                    "detail": detail,
                }))
                .collect::<Vec<_>>(),
            "comments": self.comments,
        });
        if let Some(by) = authenticated_by {
            answer["authenticated_by"] = serde_json::json!(by);
        }
        Json(answer)
    }
}

/// What vouched for a `pull_request` webhook, which settles which applications
/// may get a preview and what is asked of GitHub (GIT-026).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Vouched<'a> {
    /// The webhook secret of a GitHub App installation: the applications of
    /// the pull request are read from the database, and GitHub is asked
    /// through the installation that may act on its repository.
    App,
    /// The manual GitHub secret of the applications given, which name no
    /// connected account: only they may get a preview, and no GitHub account
    /// is asked of the repository.
    ManualSecret(&'a [oxploy_infra::db::entities::application::Model]),
}

/// What one pull-request webhook spawns previews of: the fan-out
/// context grouped so the seam variant stays a three-argument call.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpawnPreviews<'a> {
    /// The provider label the webhook came from, for the job's actor.
    pub provider_label: &'a str,
    /// The base repository's owner.
    pub owner: &'a str,
    /// The base repository's name.
    pub repo: &'a str,
    /// The branch the pull request is opened against.
    pub base_branch: &'a str,
    /// The host the pull request came from, where the payload names one.
    pub came_from: Option<&'a str>,
    /// The pull request number.
    pub pr_number: u64,
    /// The branch of its head.
    pub pr_branch: &'a str,
    /// Its title.
    pub pr_title: &'a str,
    /// The address of the pull request.
    pub pr_url: &'a str,
    /// The commit of its head, where GitHub gives it.
    pub head_sha: Option<&'a str>,
    /// Whether it comes from a fork.
    pub from_fork: bool,
    /// Who opened it, as GitHub writes the login.
    pub author: Option<&'a str>,
    /// What vouched for the webhook.
    pub vouched: Vouched<'a>,
}

/// Whether `app` is one of the applications of the pull request of `owner/repo`
/// whose base branch is `base_branch`, come from the host `came_from`, as
/// [`spawn_matching_previews`] queues a preview for it (PRV-026).
///
/// The source of the application is asked first, as [`application_of_push`]
/// asks it (GIT-044, GIT-050). A `github` source is matched by the shared
/// `owner`, `repository` and `branch`, and only where it is of the instance
/// the pull request came from (GIT-065): the pages of the account it names
/// (`hosts.pages_of`, GIT-029), which its clone goes to and so does the clone
/// of its preview, have to stand on that host ([`pages_on_push_host`]), as a
/// push matches it since GIT-061. So a pull request to `acme/api` on github.com
/// queues no preview of a `github` application of `acme/api` whose account is
/// on GitHub Enterprise Server, which is cloned from that server. A `git`
/// source is matched by the repository on github.com its clone goes to and by
/// the branch it checks out, read as [`application_of_push`] reads them
/// (GIT-051, GIT-059) ([`git_source_of_pull_request`]), and only by a pull
/// request of github.com, for the same reason. No other source is matched: a
/// `docker`, `dockerfile` or `drop` source clones no repository, and a
/// `gitlab`, `gitea` or `bitbucket` source clones one of another host,
/// whatever an earlier source left in the shared three.
///
/// `hosts` are the pages of the accounts the applications of the pull request
/// name ([`github_source_hosts`]); one that names no account is on github.com,
/// as its clone is.
pub(crate) fn application_of_pull_request(
    app: &oxploy_infra::db::entities::application::Model,
    owner: &str,
    repo: &str,
    base_branch: &str,
    came_from: Option<&str>,
    hosts: &super::github::SourceHosts,
) -> bool {
    use oxploy_infra::db::entities::enums::SourceType;
    match app.source_type {
        SourceType::Github => {
            hosts.pages_of(app.into()).is_some_and(|pages| pages_on_push_host(pages, came_from))
                && app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
                && app.branch.as_deref() == Some(base_branch)
        }
        SourceType::Git => {
            pages_on_push_host(super::github::GITHUB_PAGES, came_from)
                && git_source_of_pull_request(app, owner, repo, base_branch)
        }
        _ => false,
    }
}

/// Whether `app` is one of the applications of the repository `owner/repo`
/// come from the host `came_from`, as a closed pull request takes their
/// previews down ([`super::preview_deployment::close_pull_request_previews`]):
/// a `github` source by the shared `owner` and `repository`, and a `git`
/// source by the repository on github.com its clone goes to, read as
/// [`git_source_of_push`] reads it (GIT-051, GIT-059), whatever its branch
/// (PRV-027). Each is matched only where the host its clone goes to is the one
/// the pull request came from, as [`application_of_pull_request`] matches it
/// (GIT-065): the pages of the account a `github` source names, and github.com
/// for a `git` source. So a pull request closed on github.com takes no preview
/// of a `github` application of `acme/api` down whose account is on GitHub
/// Enterprise Server.
///
/// The source of the application is asked first, as [`application_of_pull_request`]
/// asks it (GIT-044, GIT-050): no other source is matched, whatever an earlier
/// source left in the shared two.
pub(crate) fn application_of_repository(
    app: &oxploy_infra::db::entities::application::Model,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    hosts: &super::github::SourceHosts,
) -> bool {
    use oxploy_infra::db::entities::enums::SourceType;
    match app.source_type {
        SourceType::Github => {
            hosts.pages_of(app.into()).is_some_and(|pages| pages_on_push_host(pages, came_from))
                && app.owner.as_deref() == Some(owner)
                && app.repository.as_deref() == Some(repo)
        }
        SourceType::Git => {
            pages_on_push_host(super::github::GITHUB_PAGES, came_from)
                && git_source_of_repository(app, owner, repo)
        }
        _ => false,
    }
}

/// The pages of the accounts the `github` applications among `apps` name
/// ([`super::github::SourceHosts::read`]), read in one query: the host the
/// clone of each goes to, which a pull request has to come from to queue its
/// preview or to take one down (GIT-065). An application naming no account is
/// on github.com, as its clone is, and none is read for it.
///
/// # Errors
///
/// [`ApiError::Internal`] when an account could not be read.
pub(crate) async fn github_source_hosts(
    state: &AppState,
    apps: &[oxploy_infra::db::entities::application::Model],
) -> Result<super::github::SourceHosts, ApiError> {
    use oxploy_infra::db::entities::enums::SourceType;
    super::github::SourceHosts::read(
        &state.db,
        apps.iter()
            .filter(|app| app.source_type == SourceType::Github)
            .map(super::github::RepositorySource::from),
    )
    .await
}

/// Spawn a preview deployment for a pull-request webhook
/// (notifications-git task 6).
///
/// Mirrors the authed `preview_deploy` flow: creates the preview record and
/// queues its deploy, which builds the PR branch as the generated preview
/// subdomain. Only fires for applications with preview deployments enabled. A
/// pull request pushed to again has its preview deployed again: the row it
/// already has, with the branch and the title of the push, under the same id
/// and subdomain (PRV-011).
///
/// The applications are those with a `github` source whose `owner`, `repository`
/// and `branch` name the repository of the pull request and its base branch,
/// and those with a `git` source that is cloned from the repository on github.com
/// and from the base branch, as its clone reads the two (PRV-026, GIT-059), as
/// [`application_of_pull_request`] asks first what the source of each is: no
/// other source is matched, whatever an earlier source left in the shared three
/// (GIT-050). Each is matched only where the host its clone goes to is the one
/// the pull request came from (`came_from`, GIT-065), so that an application
/// of its own instance alone gets a preview. The latter name no GitHub account,
/// so their preview is queued with the one whose App installation was asked of
/// the pull request among the accounts of the host it came from
/// ([`super::github::webhook_account`], PRV-025, GIT-070), and its clone takes
/// a token of it, as a preview made by hand does (PRV-022, PRV-023). Where no
/// account answers, they get no preview, and the pull request is told why.
///
/// `vouched` says what signed the webhook ([`Vouched`]). Where it is the manual
/// secret of applications with no connected account (GIT-026), only those may
/// get a preview, and no GitHub account is asked: a `git` source then clones
/// with no token, as the deploys of its application do, and a pull request
/// from a fork is judged without asking what its author may do in the
/// repository ([`super::github::fork_preview_unasked`]). No account is read for
/// them either, as each names none ([`github_source_hosts`]).
///
/// A pull request from a fork is built only for a collaborator of the
/// repository, or when public pull request deployments are on (PRV-007,
/// PRV-009); `author` is who opened it. The head of a fork is on no branch of
/// the base repository, so the preview is built from `head_sha`, the commit
/// GitHub gives, which the clone fetches where GitHub keeps it (PRV-014). A
/// fork whose author is no collaborator is built with the application's
/// `previewEnv` overlay alone (PRV-015). The limit of previews of each
/// application stands (PRV-006). What is not built is said in a comment for
/// the pull request, in [`PreviewSpawn::comments`].
// Webhook fan-out context; grouping the params would churn all callers.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn spawn_matching_previews(
    state: &AppState,
    provider_label: &str,
    owner: &str,
    repo: &str,
    base_branch: &str,
    came_from: Option<&str>,
    pr_number: u64,
    pr_branch: &str,
    pr_title: &str,
    pr_url: &str,
    head_sha: Option<&str>,
    from_fork: bool,
    author: Option<&str>,
    vouched: Vouched<'_>,
) -> Result<PreviewSpawn, ApiError> {
    spawn_matching_previews_with_filter(
        state,
        &SpawnPreviews {
            provider_label,
            owner,
            repo,
            base_branch,
            came_from,
            pr_number,
            pr_branch,
            pr_title,
            pr_url,
            head_sha,
            from_fork,
            author,
            vouched,
        },
        &super::github::on_github_itself,
    )
    .await
}

/// [`spawn_matching_previews`] with the GitHub accounts to ask given
/// instead of only those on GitHub itself: the seam the in-crate tests
/// spawn through a fake enterprise account with. Production asks
/// through [`super::github::on_github_itself`] alone, as documented
/// there.
pub(crate) async fn spawn_matching_previews_with_filter(
    state: &AppState,
    request: &SpawnPreviews<'_>,
    ask_accounts: &(dyn Fn(&oxploy_infra::db::entities::github::Model) -> bool + Sync),
) -> Result<PreviewSpawn, ApiError> {
    let SpawnPreviews {
        provider_label,
        owner,
        repo,
        base_branch,
        came_from,
        pr_number,
        pr_branch,
        pr_title,
        pr_url,
        head_sha,
        from_fork,
        author,
        vouched,
    } = *request;
    use sea_orm::TransactionTrait;

    let applications = match vouched {
        Vouched::App => oxploy_infra::db::services::core::find_all_applications(&state.db).await?,
        Vouched::ManualSecret(signed) => signed.to_vec(),
    };
    // The pages of the accounts the applications name (GIT-065), read where
    // they name one: those the manual secret signed name none, so each of them
    // is on github.com, as its clone is.
    let hosts = github_source_hosts(state, &applications).await?;
    let matching: Vec<_> = applications
        .into_iter()
        .filter(|app| {
            app.is_preview_deployments_active == Some(true)
                && application_of_pull_request(app, owner, repo, base_branch, came_from, &hosts)
        })
        .collect();

    // The GitHub account whose App installation speaks for the repository of
    // the pull request on the host it came from (PRV-025, GIT-070). An
    // application with a `git` source names none of its own, and the clone of
    // its preview takes a token of this one (PRV-026). It is asked of the pull
    // request once, where there is such an application, and nothing is asked
    // where there is none, nor where the manual secret of applications that
    // name no account signed the webhook.
    let asks_github = matches!(vouched, Vouched::App);
    let account = if asks_github
        && matching.iter().any(|app| git_source_of_pull_request(app, owner, repo, base_branch))
    {
        Some(
            super::github::webhook_account_with(
                state,
                owner,
                repo,
                came_from,
                pr_number,
                ask_accounts,
            )
            .await,
        )
    } else {
        None
    };

    // The head of a pull request from a fork, as GitHub writes a commit. A
    // value that is no commit pins nothing: the clone then asks for the branch
    // as it did before, and says when the repository has it not.
    let fork_head = from_fork
        .then_some(head_sha)
        .flatten()
        .and_then(|sha| oxploy_domain::git_branch::validate_commit_sha(sha).ok());

    let mut spawn = PreviewSpawn::default();
    let mut started = Vec::new();
    for app in matching {
        // A branch of the repository itself can only be pushed by someone who
        // may write to it, so only a fork is asked about its author, through an
        // account of the host the pull request came from.
        let fork = if from_fork {
            if asks_github {
                super::github::fork_preview(state, &app, owner, repo, came_from, pr_number, author)
                    .await
            } else {
                super::github::fork_preview_unasked(&app, owner, repo, author)
            }
        } else {
            super::github::ForkPreview { blocked: None, author_is_collaborator: true }
        };
        if let Some(reason) = fork.blocked {
            tracing::info!(
                application_id = %app.application_id,
                pull_request_number = pr_number,
                reason = %reason,
                "pull request from a fork gets no preview"
            );
            spawn
                .comments
                .push(oxploy_domain::preview::preview_blocked_comment(&app.name, &reason));
            spawn.skipped.push(("blocked", app.name.clone(), reason));
            continue;
        }

        // An application with a `git` source on github.com clones through the
        // account asked of the pull request. Where none answered, its clone
        // would take no token, so nothing is queued, as a preview made by hand
        // queues none (PRV-023). Where no account is asked, because the manual
        // secret of the application signed the webhook, its clone takes none,
        // as the deploys of its application do (GIT-026).
        let github_id = if git_source_of_pull_request(&app, owner, repo, base_branch) {
            match account.as_ref() {
                // No account is asked: the clone reads the repository as the
                // deploys of its application do, with no token.
                None => None,
                Some(asked) => match asked {
                    Ok(account) => Some(account.github_id.clone()),
                    Err(error) => {
                        let reason = format!(
                            "no GitHub account whose App installation may read the repository \
                             was found ({}), so its clone would take no token",
                            detail_of(error)
                        );
                        tracing::info!(
                            application_id = %app.application_id,
                            pull_request_number = pr_number,
                            error = %detail_of(error),
                            "pull request gets no preview: no GitHub account to clone its \
                             repository through was found"
                        );
                        spawn.comments.push(oxploy_domain::preview::preview_blocked_comment(
                            &app.name, &reason,
                        ));
                        spawn.skipped.push(("no_github_account", app.name.clone(), reason));
                        continue;
                    }
                },
            }
        } else {
            None
        };

        let subdomain =
            oxploy_domain::preview::generate_preview_subdomain(&app.app_name, pr_number);

        // One transaction per application: the preview record, its deployment
        // record, the deployments this one supersedes and its job are written
        // together, so a job the queue refuses leaves no record behind
        // (JOB-022). A preview the application already keeps for that pull
        // request is the one deployed again, under its id and its subdomain,
        // with the branch and the title of the push (PRV-011).
        let tx = state.db.begin().await?;
        let number = pr_number.to_string();
        if let Some((limit, others)) =
            super::preview_deployment::preview_limit_under_lock(&tx, &app, |preview| {
                preview.pull_request_number == number
            })
            .await?
        {
            tracing::info!(
                application_id = %app.application_id,
                pull_request_number = pr_number,
                limit,
                "pull request gets no preview: the preview limit is reached"
            );
            spawn
                .comments
                .push(oxploy_domain::preview::preview_limit_comment(&app.name, limit, others));
            spawn.skipped.push((
                "preview_limit",
                app.name.clone(),
                format!(
                    "the application keeps at most {limit} preview(s) and {others} already stand"
                ),
            ));
            continue;
        }

        let preview = oxploy_infra::db::services::infra::upsert_preview_deployment(
            &tx,
            pr_branch.to_owned(),
            pr_number.to_string(),
            pr_number.to_string(),
            pr_url.to_owned(),
            Some(pr_title.to_owned()),
            subdomain,
            app.application_id.clone(),
        )
        .await?;
        let subdomain = preview.app_name.clone();
        let build = super::preview_deployment::PreviewBuild {
            branch: pr_branch.to_owned(),
            commit_sha: fork_head.clone(),
            pull_request_head: fork_head.as_ref().map(|_| pr_number),
            is_public_pull_request: from_fork && !fork.author_is_collaborator,
            github_id,
            docker_image: None,
        };
        super::preview_deployment::queue_preview_deploy(
            &tx,
            &state.config.data_dir,
            &app,
            &preview,
            &build,
            oxploy_jobs::queue::Actor::Webhook(provider_label.to_owned()),
        )
        .await?;
        tx.commit().await?;

        let addresses =
            super::preview_deployment::preview_addresses(state, &app, &subdomain, Some(pr_number))
                .await;
        started.push((app.name.clone(), addresses));
        spawn.previews.push(subdomain);
    }
    if !started.is_empty() {
        spawn.comments.push(oxploy_domain::preview::preview_started_comment(&started));
    }
    Ok(spawn)
}

/// Whether an application has a `git` source that is cloned from `owner/repo`
/// on github.com (PRV-026), whatever its branch.
///
/// The repository is read as its clone reads it, as [`git_source_of_push`] reads
/// it (GIT-051, GIT-059): what its `custom_git_url` names on github.com where
/// that is not empty, and else what the URL its shared `repository` holds names
/// there where it is one of its own
/// ([`super::preview_deployment::cloned_github_repository`]).
///
/// GitHub knows a repository by its names whatever their case, and a `git`
/// URL is written by hand, so the owner and the repository are read as GitHub reads
/// them.
pub(crate) fn git_source_of_repository(
    app: &oxploy_infra::db::entities::application::Model,
    owner: &str,
    repo: &str,
) -> bool {
    use oxploy_infra::db::entities::enums::SourceType;
    app.source_type == SourceType::Git
        && super::preview_deployment::cloned_github_repository(
            app.custom_git_url.as_deref(),
            app.repository.as_deref(),
        )
        .is_some_and(|(url_owner, url_repo)| {
            url_owner.eq_ignore_ascii_case(owner) && url_repo.eq_ignore_ascii_case(repo)
        })
}

/// Whether an application has a `git` source that is cloned from `owner/repo`
/// on github.com and from `base_branch` (PRV-026).
///
/// The repository is read as its clone reads it ([`git_source_of_repository`]).
/// So is the branch, through
/// [`oxploy_jobs::deploy::git_clone_branch`]: the one its `custom_git_branch`
/// holds where that is not empty, and else the shared `branch` (GIT-059). It
/// is compared as it is stored, since git tells two apart by case.
fn git_source_of_pull_request(
    app: &oxploy_infra::db::entities::application::Model,
    owner: &str,
    repo: &str,
    base_branch: &str,
) -> bool {
    oxploy_jobs::deploy::git_clone_branch(app.custom_git_branch.as_deref(), app.branch.as_deref())
        .is_some_and(|branch| branch == base_branch)
        && git_source_of_repository(app, owner, repo)
}

/// Whether `push` is a push to the repository and the branch a `git` source is
/// cloned from (GIT-014, GIT-044, GIT-051, GIT-052), read as its clone reads
/// them.
///
/// The repository is the URL its `custom_git_url` holds where that is not
/// empty, and else the URL its shared `repository` holds where it is one of its
/// own ([`super::github::git_repo_url`], as `repo_url` of its answer names it).
/// It is matched by its host as well as by the end of its path
/// ([`path_names`]): the host must be the one the push came from
/// ([`push_host`]), so a GitHub push to `acme/api` deploys no `git` application
/// at `https://gitlab.com/acme/api.git`. Where no host of the push is known, as
/// a Soft Serve push names none and its repositories only by name (GIT-021),
/// the path alone is compared. The branch is the one
/// [`oxploy_jobs::deploy::git_clone_branch`] reads: the one its
/// `custom_git_branch` holds where that is not empty, and else the shared
/// `branch`, compared as it is stored, since git tells two apart by case.
///
/// One reading for the receivers of the four hosts ([`application_of_push`])
/// and for the manual secret of an application (`names` of
/// [`super::manual_webhook`]), so that both deploy the same applications.
pub(crate) fn git_source_of_push(
    app: &oxploy_infra::db::entities::application::Model,
    push: &super::manual_webhook::Push<'_>,
) -> bool {
    let cloned_branch = oxploy_jobs::deploy::git_clone_branch(
        app.custom_git_branch.as_deref(),
        app.branch.as_deref(),
    );
    !push.branch.is_empty()
        && cloned_branch.as_deref() == Some(push.branch)
        && super::github::git_repo_url(app.custom_git_url.as_deref(), app.repository.as_deref())
            .and_then(|url| super::preview_deployment::git_url_host_and_path(&url))
            .is_some_and(|(host, path)| {
                push.instance.is_none_or(|came_from| came_from.eq_ignore_ascii_case(&host))
                    && path_names(&path, push.owner, push.repository)
            })
}

/// Whether the repository path of a git URL names the repository of a push.
///
/// The path is compared with no difference of case, as the hosts compare
/// their repository names. It is the `owner/repository`, or ends with it: a
/// self-hosted host can serve its repositories under a sub-path.
fn path_names(path: &str, owner: Option<&str>, repository: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let wanted = match owner {
        Some(owner) => {
            format!("{}/{}", owner.to_ascii_lowercase(), repository.to_ascii_lowercase())
        }
        None => repository.to_ascii_lowercase(),
    };
    path == wanted || path.ends_with(&format!("/{wanted}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- GitProviderResponse (Serialize) ----

    #[test]
    fn test_git_provider_response_serialize_full() {
        let resp = GitProviderResponse {
            id: "gp-123".into(),
            name: "my-github".into(),
            provider_type: "github".into(),
            organization_id: "org-abc".into(),
            user_id: "user-xyz".into(),
            shared_with_organization: true,
            created_at: "2025-06-15T10:00:00Z".into(),
            broken_reason: None,
            broken_at: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "gp-123");
        assert_eq!(json["name"], "my-github");
        assert_eq!(json["provider_type"], "github");
        assert_eq!(json["organization_id"], "org-abc");
        assert_eq!(json["user_id"], "user-xyz");
        assert_eq!(json["shared_with_organization"], true);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_git_provider_response_serialize_not_shared() {
        let resp = GitProviderResponse {
            id: "gp-456".into(),
            name: "personal-gitlab".into(),
            provider_type: "gitlab".into(),
            organization_id: "org-abc".into(),
            user_id: "user-1".into(),
            shared_with_organization: false,
            created_at: "2025-01-01T00:00:00Z".into(),
            broken_reason: None,
            broken_at: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["shared_with_organization"], false);
        assert_eq!(json["provider_type"], "gitlab");
    }

    // ---- CreateGitProviderRequest (Deserialize + Validate) ----

    #[test]
    fn test_create_git_provider_request_deserialize_valid() {
        let raw = r#"{"name":"my-github","provider_type":"github","organization_id":"org-1","user_id":"user-1"}"#;
        let req: CreateGitProviderRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "my-github");
        assert_eq!(req.provider_type, "github");
        assert_eq!(req.organization_id, "org-1");
        assert_eq!(req.user_id.as_deref(), Some("user-1"));
    }

    #[test]
    fn test_create_git_provider_request_deserialize_all_types() {
        for provider in &["github", "gitlab", "bitbucket", "gitea", "custom"] {
            let raw = format!(
                r#"{{"name":"p-{provider}","provider_type":"{provider}","organization_id":"o","user_id":"u"}}"#
            );
            let req: CreateGitProviderRequest = serde_json::from_str(&raw).expect("deserialize");
            assert_eq!(req.provider_type, *provider);
        }
    }

    #[test]
    fn test_create_git_provider_request_validate_valid() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_git_provider_request_validate_empty_name() {
        let req = CreateGitProviderRequest {
            name: String::new(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_validate_name_too_long() {
        let req = CreateGitProviderRequest {
            name: "a".repeat(101).into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_validate_empty_provider_type() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: String::new(),
            organization_id: "org-1".into(),
            user_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_git_provider_request_ignores_a_missing_user_id() {
        let req = CreateGitProviderRequest {
            name: "my-provider".into(),
            provider_type: "github".into(),
            organization_id: "org-1".into(),
            user_id: None,
        };
        assert!(req.validate().is_ok());
    }

    /// PRV-026: a pull-request webhook spawns the preview of a `git`
    /// source on github.com with the GitHub account asked of the pull
    /// request, and skips it reported when no account may be asked.
    /// The ask predicate is the seam's: production passes
    /// `on_github_itself`, which in-crate tests cannot stand a fake
    /// enterprise account in for (its API is the fake's, its pages are
    /// not github.com's).
    #[tokio::test]
    async fn spawn_git_source_preview_carries_the_asked_account() {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, BuildType, CertificateType, GitProviderType, SourceType,
        };
        use oxploy_test_support::fixtures::{FakeGitHub, FakeGitHubRoute};
        use sea_orm::{ActiveModelTrait as _, EntityTrait as _, Set};
        let state = AppState::new_test(oxploy_test_support::db::create_test_db_core().await);
        oxploy_test_support::fixtures::seed_user_org(&state.db, "user-spawn", "org-spawn")
            .await
            .unwrap();
        let stamp = chrono::Utc::now().naive_utc().format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        oxploy_infra::db::entities::project::ActiveModel {
            project_id: Set("prj-spawn".to_owned()),
            name: Set("Spawn Project".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            organization_id: Set("org-spawn".to_owned()),
            env: Set(String::new()),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::environment::ActiveModel {
            environment_id: Set("env-spawn".to_owned()),
            name: Set("production".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            env: Set(String::new()),
            project_id: Set("prj-spawn".to_owned()),
            is_default: Set(true),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::application::ActiveModel {
            application_id: Set("app-spawn".to_owned()),
            name: Set("spawnapp".to_owned()),
            app_name: Set("spawnapp".to_owned()),
            source_type: Set(SourceType::Git),
            build_type: Set(BuildType::Nixpacks),
            application_status: Set(ApplicationStatus::Idle),
            preview_certificate_type: Set(CertificateType::None),
            replicas: Set(1),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            environment_id: Set("env-spawn".to_owned()),
            custom_git_url: Set(Some("https://github.com/org/api.git".to_owned())),
            repository: Set(Some("https://github.com/org/api.git".to_owned())),
            custom_git_branch: Set(Some("main".to_owned())),
            branch: Set(Some("main".to_owned())),
            is_preview_deployments_active: Set(Some(true)),
            ..Default::default()
        }
        .insert(&state.db)
        .await
        .unwrap();
        let head_sha = "c".repeat(40);
        let pr_body = format!(
            "{{\"number\":7,\"title\":\"Feat\",\"html_url\":\"https://github.com/org/api/pull/7\",\"state\":\"open\",\"base\":{{\"ref\":\"main\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"org/api\",\"id\":111,\"fork\":false}}}},\"head\":{{\"ref\":\"feat-x\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"org/api\",\"id\":111,\"fork\":false}}}},\"user\":{{\"login\":\"dev\"}}}}",
            "b".repeat(40),
            head_sha
        );
        let fake = FakeGitHub::start(vec![
            FakeGitHubRoute {
                method: "POST",
                contains: "/access_tokens",
                status: 201,
                body: "{\"token\":\"fake-token\"}",
            },
            FakeGitHubRoute {
                method: "GET",
                contains: "/pulls/",
                status: 200,
                body: Box::leak(pr_body.into_boxed_str()),
            },
        ])
        .await;
        oxploy_infra::db::entities::git_provider::ActiveModel {
            git_provider_id: Set("gp-spawn".to_owned()),
            name: Set("gp-spawn".to_owned()),
            provider_type: Set(GitProviderType::Github),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            organization_id: Set("org-spawn".to_owned()),
            user_id: Set("user-spawn".to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::github::ActiveModel {
            github_id: Set("gh-spawn".to_owned()),
            github_app_name: Set(None),
            github_app_id: Set(Some(4242)),
            github_client_id: Set(None),
            github_client_secret: Set(None),
            github_installation_id: Set(Some("333".to_owned())),
            github_private_key: Set(Some(oxploy_test_support::fixtures::TEST_RSA_PEM.to_owned())),
            github_webhook_secret: Set(None),
            git_provider_id: Set("gp-spawn".to_owned()),
            github_url: Set(fake.base_url()),
            github_app_permissions: Set(None),
            github_app_events: Set(None),
            github_missing_permissions: Set(None),
            github_permissions_synced_at: Set(None),
            github_permissions_sync_error: Set(None),
        }
        .insert(&state.db)
        .await
        .unwrap();

        let spawn = spawn_matching_previews_with_filter(
            &state,
            &SpawnPreviews {
                provider_label: "github",
                owner: "org",
                repo: "api",
                base_branch: "main",
                came_from: Some("github.com"),
                pr_number: 7,
                pr_branch: "feat-x",
                pr_title: "Feat",
                pr_url: "https://github.com/org/api/pull/7",
                head_sha: Some(head_sha.as_str()),
                from_fork: false,
                author: Some("dev"),
                vouched: Vouched::App,
            },
            &|_| true,
        )
        .await
        .unwrap();
        assert_eq!(spawn.previews.len(), 1, "no preview spawned: {:?}", spawn.skipped);
        let jobs = oxploy_infra::db::entities::job::Entity::find().all(&state.db).await.unwrap();
        let job = jobs
            .iter()
            .find(|row| {
                row.payload.get("application_id").and_then(|v| v.as_str()) == Some("app-spawn")
            })
            .expect("the preview queued a job");
        assert_eq!(
            job.payload.get("github_id").and_then(|v| v.as_str()),
            Some("gh-spawn"),
            "{}",
            job.payload
        );
        assert_eq!(
            job.payload.get("repository").and_then(|v| v.as_str()),
            Some("https://github.com/org/api.git"),
            "{}",
            job.payload
        );

        // PRV-028: the same spawn finds a `git` source whose URL is the
        // SSH form with its host in another case.
        oxploy_infra::db::entities::application::ActiveModel {
            application_id: Set("app-spawn2".to_owned()),
            name: Set("spawncase".to_owned()),
            app_name: Set("spawncase".to_owned()),
            source_type: Set(SourceType::Git),
            build_type: Set(BuildType::Nixpacks),
            application_status: Set(ApplicationStatus::Idle),
            preview_certificate_type: Set(CertificateType::None),
            replicas: Set(1),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            environment_id: Set("env-spawn".to_owned()),
            custom_git_url: Set(Some("git@GitHub.com:org/api.git".to_owned())),
            custom_git_branch: Set(Some("main".to_owned())),
            branch: Set(Some("main".to_owned())),
            repository: Set(Some("git@GitHub.com:org/api.git".to_owned())),
            is_preview_deployments_active: Set(Some(true)),
            ..Default::default()
        }
        .insert(&state.db)
        .await
        .unwrap();
        let cased = spawn_matching_previews_with_filter(
            &state,
            &SpawnPreviews {
                provider_label: "github",
                owner: "org",
                repo: "api",
                base_branch: "main",
                came_from: Some("github.com"),
                pr_number: 9,
                pr_branch: "feat-x",
                pr_title: "Feat three",
                pr_url: "https://github.com/org/api/pull/9",
                head_sha: Some(head_sha.as_str()),
                from_fork: false,
                author: Some("dev"),
                vouched: Vouched::App,
            },
            &|_| true,
        )
        .await
        .unwrap();
        assert_eq!(cased.previews.len(), 2, "both git-source apps spawned: {:?}", cased.skipped);
        let skipped = spawn_matching_previews_with_filter(
            &state,
            &SpawnPreviews {
                provider_label: "github",
                owner: "org",
                repo: "api",
                base_branch: "main",
                came_from: Some("github.com"),
                pr_number: 8,
                pr_branch: "feat-x",
                pr_title: "Feat two",
                pr_url: "https://github.com/org/api/pull/8",
                head_sha: Some(head_sha.as_str()),
                from_fork: false,
                author: Some("dev"),
                vouched: Vouched::App,
            },
            &|_| false,
        )
        .await
        .unwrap();
        assert!(skipped.previews.is_empty(), "a preview spawned with no account asked");
        assert_eq!(
            skipped.skipped.first().map(|(reason, _, _)| *reason),
            Some("no_github_account")
        );
    }
}
