//! The GitHub App manifest flow (P10.S02, GIT-010) and what GitHub says a
//! GitHub App may do (GIT-016).
//!
//! A member starts the flow for a git provider of the GitHub kind
//! (`POST /github/{id}/manifest`). The browser posts the manifest to GitHub,
//! which sends it back to `/github/manifest/{id}/callback` with a code. The
//! code is exchanged for the App: its id, its private key and the secret of
//! its webhook, stored encrypted. The answer leads to the page where the App
//! is installed, and GitHub then sends the browser to
//! `/github/manifest/{id}/installed` with the installation, which is checked
//! to be of the App before it is written.
//!
//! The `state` of each step is signed and lives ten minutes
//! (`oxploy_auth::sign_state`). It names the provider and the member who
//! started the step, so a state issued for another provider, for another
//! member or for the other step is refused.
//!
//! The account is written in one transaction that locks the row of the
//! provider first, as `POST /{host}/{id}/account` locks it (GIT-032): a
//! provider deleted meanwhile gets no account, and the callback answers `404`.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider;
use crate::routers::git_provider_account;
use crate::routers::github::{account_of, private_key_of};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use garde::Validate;
use oxploy_domain::id::GithubId;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_infra::db::entities::github;
use oxploy_providers::github_app::{self, ManifestApp, REQUIRED_PERMISSIONS};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseTransaction, EntityTrait, QueryFilter, QuerySelect, Set,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tracing::instrument;

/// The `provider` of the signed state of the step that makes the App.
fn manifest_step(provider_id: &str) -> String {
    format!("github_manifest:{provider_id}")
}

/// The `provider` of the signed state of the step that installs the App.
fn install_step(provider_id: &str) -> String {
    format!("github_install:{provider_id}")
}

/// A state that is refused.
fn state_mismatch() -> ApiError {
    ApiError::BadRequest(
        "invalid or expired state: it was not issued for this provider, this step and the member \
         who asks, or it is no longer valid"
            .to_owned(),
    )
}

/// Whether the caller is a browser navigation, as GitHub's sends to the
/// callbacks: its `Accept` asks for HTML. An API client that asks for JSON
/// (or nothing) keeps the JSON answer (P17.S19).
fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"))
}

/// Where a browser navigation is sent instead of a JSON document: the Git
/// Providers page, whose GitHub App section says what became of the App and
/// of its installation (P17.S19, UI-037).
fn git_providers_redirect(state: &AppState) -> Response {
    let panel = state.config.admin_url().trim_end_matches('/');
    let location = format!("{panel}/#/dashboard/settings/git-providers");
    let value = HeaderValue::from_str(&location)
        .unwrap_or_else(|_| HeaderValue::from_static("/#/dashboard/settings/git-providers"));
    (StatusCode::SEE_OTHER, [(header::LOCATION, value)]).into_response()
}

/// Check the state of a step: signed, still valid, issued for this provider
/// and this step, and for the member who asks.
fn verify_step(token: &str, step: &str, auth: &AuthUser) -> Result<(), ApiError> {
    let payload = oxploy_auth::verify_state(token, step).map_err(|_| state_mismatch())?;
    if payload.user_id.as_ref().is_none_or(|user| *user != auth.user_id()) {
        return Err(state_mismatch());
    }
    Ok(())
}

/// Refuse a provider the caller may not give a GitHub App to: one of another
/// kind than GitHub, and one only the member who made it or an admin may
/// write, as `P10.S06` lets them write any account of it.
fn require_github_provider(provider: &GitProviderModel, auth: &AuthUser) -> Result<(), ApiError> {
    if !matches!(provider.provider_type, GitProviderType::Github) {
        return Err(ApiError::BadRequest("Provider is not a GitHub provider".to_owned()));
    }
    if !auth.is_admin() && provider.user_id != auth.user_id() {
        return Err(ApiError::Forbidden(
            "only the member who made a git provider or an admin can give it a GitHub App"
                .to_owned(),
        ));
    }
    Ok(())
}

/// The provider `id` as one the caller may give a GitHub App to.
///
/// One of another organization answers `404`, as [`git_provider::load_provider`]
/// does.
async fn github_provider_of(
    state: &AppState,
    auth: &AuthUser,
    id: &str,
) -> Result<GitProviderModel, ApiError> {
    let provider = git_provider::load_provider(&state.db, auth, id).await?;
    require_github_provider(&provider, auth)?;
    Ok(provider)
}

/// Begin the transaction that writes the GitHub account of the provider `id`
/// and lock the provider's row in it first, as `POST /{host}/{id}/account`
/// does to make an account (GIT-032).
///
/// A `DELETE /git-providers/{id}` that holds the row takes the accounts of
/// the provider with it, and one that finds it held waits for this
/// transaction: either way the account is written for a provider that exists,
/// or not at all. `None` when there is no such provider by then, and nothing
/// is written: the caller answers `404`. GitHub is never asked while the row
/// is held.
async fn held_provider(
    tx: &DatabaseTransaction,
    id: &str,
) -> Result<Option<GitProviderModel>, ApiError> {
    Ok(oxploy_infra::db::entities::git_provider::Entity::find_by_id(id)
        .lock_exclusive()
        .one(tx)
        .await?)
}

/// Refuse to make a new App for an account that already holds one: the
/// credentials of an App in use are not overwritten by a flow that was
/// started again, or by a callback that is sent twice.
fn refuse_app_already_held(account: &Option<github::Model>) -> Result<(), ApiError> {
    if account.as_ref().is_some_and(|account| account.github_app_id.is_some()) {
        return Err(ApiError::Conflict(
            "this provider already has a GitHub App; make another provider for a new App"
                .to_owned(),
        ));
    }
    Ok(())
}

/// The API of the GitHub the account of a provider is on, GitHub's own when
/// there is no account yet.
fn api_base_of(account: &Option<github::Model>) -> String {
    let url = account.as_ref().map_or("", |account| account.github_url.as_str());
    github_app::api_base_of(url).to_owned()
}

/// Put the GitHub the App is made on (`github_url`) on the account of a
/// provider, making the account when it has none.
///
/// `tx` is the transaction that holds the row of the provider.
async fn account_on_github(
    tx: &DatabaseTransaction,
    provider: &GitProviderModel,
    account: Option<github::Model>,
    github_url: Option<&str>,
) -> Result<Option<github::Model>, ApiError> {
    let Some(given) = github_url.map(str::trim).filter(|given| !given.is_empty()) else {
        return Ok(account);
    };
    let github_url = git_provider_account::github_url_of(given)?;
    if account.as_ref().is_some_and(|account| account.github_url == github_url) {
        return Ok(account);
    }
    let account = match account {
        Some(account) => {
            let mut active: github::ActiveModel = account.into();
            active.github_url = Set(github_url);
            active.update(tx).await?
        }
        None => {
            github::ActiveModel {
                github_id: Set(GithubId::new().to_string()),
                git_provider_id: Set(provider.git_provider_id.clone()),
                github_url: Set(github_url),
                ..Default::default()
            }
            .insert(tx)
            .await?
        }
    };
    Ok(Some(account))
}

/// The data key, without which the credentials of a GitHub App are not stored.
///
/// Without `OXPLOY_DATA_KEY` there is nothing to encrypt with, and a private
/// key or a webhook secret in the clear is what the rule on secrets forbids,
/// so the answer is `503`, as it is for an AI provider key. It is asked for
/// before anything is sent to GitHub, so that no App is made whose
/// credentials could not be stored.
fn require_data_key(state: &AppState) -> Result<(), ApiError> {
    state.encryption_key.as_deref().map(|_| ()).ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid: the credentials of a GitHub App are \
             not stored unencrypted. Set it to a 32-byte hex AES-256 key (see \
             docs/configuration.md) and restart the server."
                .to_owned(),
        )
    })
}

/// Store a secret of a GitHub App, encrypted under the data key.
fn seal(state: &AppState, secret: &str) -> Result<String, ApiError> {
    let key = state.encryption_key.as_deref();
    crate::crypto::encrypt_value(key, secret).map_err(ApiError::from)
}

/// The code as GitHub sent it. It is put into the path of a request, so it
/// may hold letters, digits, `-` and `_` and nothing else.
fn manifest_code(code: &str) -> Result<&str, ApiError> {
    let plain = !code.is_empty()
        && code.len() <= 200
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    plain
        .then_some(code)
        .ok_or_else(|| ApiError::BadRequest("code must be the code GitHub sent back".to_owned()))
}

/// The installation as GitHub numbers it.
fn installation_id_of(raw: &str) -> Result<u64, ApiError> {
    raw.parse::<u64>().ok().filter(|id| *id > 0).ok_or_else(|| {
        ApiError::BadRequest("installation_id must be the number GitHub sent".to_owned())
    })
}

/// The permissions Oxploy needs that an account says its App lacks, as the
/// last reading wrote them.
fn stored_missing(account: &github::Model) -> Option<Vec<String>> {
    account
        .github_missing_permissions
        .as_deref()
        .and_then(|stored| serde_json::from_str(stored).ok())
}

/// What an account keeps as JSON text, read back; `None` when it holds nothing.
fn stored_json(stored: Option<&str>) -> Option<serde_json::Value> {
    stored.and_then(|stored| serde_json::from_str(stored).ok())
}

/// Write the App of a manifest answer to an account. `sealed` holds the
/// client secret, the private key and the webhook secret, encrypted.
fn set_app(active: &mut github::ActiveModel, app: &ManifestApp, app_id: i32, sealed: [String; 3]) {
    let [client_secret, private_key, webhook_secret] = sealed;
    active.github_app_name = Set(Some(app.slug.clone()));
    active.github_app_id = Set(Some(app_id));
    active.github_client_id = Set(Some(app.client_id.clone()));
    active.github_client_secret = Set(Some(client_secret));
    active.github_private_key = Set(Some(private_key));
    active.github_webhook_secret = Set(Some(webhook_secret));
}

/// Store the App GitHub made of a manifest on the account of a provider
/// (`set_app`), making the account when the provider has none. Answers the id
/// of the account.
///
/// `tx` is the transaction that holds the row of the provider.
async fn store_app(
    tx: &DatabaseTransaction,
    provider: &GitProviderModel,
    account: Option<github::Model>,
    app: &ManifestApp,
    app_id: i32,
    sealed: [String; 3],
) -> Result<String, ApiError> {
    if let Some(account) = account {
        let mut active: github::ActiveModel = account.into();
        set_app(&mut active, app, app_id, sealed);
        Ok(active.update(tx).await?.github_id)
    } else {
        let mut active = github::ActiveModel {
            github_id: Set(GithubId::new().to_string()),
            git_provider_id: Set(provider.git_provider_id.clone()),
            github_url: Set(String::new()),
            ..Default::default()
        };
        set_app(&mut active, app, app_id, sealed);
        Ok(active.insert(tx).await?.github_id)
    }
}

/// The answer of the callback when its provider is gone by the time the App
/// is stored (GIT-032): GitHub made the App already, and nothing here holds
/// its private key or the secret of its webhook.
fn app_stored_nowhere(id: &str) -> ApiError {
    ApiError::NotFound(format!(
        "git provider {id} not found: it was deleted while GitHub made the App. The App was made \
         on GitHub and is stored nowhere, so nothing deploys with it here; make another provider \
         for a new App"
    ))
}

/// Request body of `POST /github/{id}/manifest`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct StartManifestRequest {
    /// Name of the GitHub App as GitHub shows it. The provider's name when absent.
    #[garde(length(min = 1, max = 30))]
    pub name: Option<String>,
    /// The API of the GitHub the App is made on, as
    /// `https://github.example.com/api/v3` on GitHub Enterprise Server. Left
    /// out or empty: GitHub's own, or the one the account already names.
    #[garde(skip)]
    pub github_url: Option<String>,
}

/// The answer of `POST /github/{id}/manifest`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ManifestStart {
    /// Where the browser posts `manifest` in a form: GitHub's page that makes
    /// an App of it, with the state in its query.
    pub url: String,
    /// The signed state of this step, which GitHub sends back with the code.
    pub state: String,
    /// What the form posts in its `manifest` field.
    pub manifest: serde_json::Value,
}

/// Start the manifest flow for a GitHub provider (GIT-010).
///
/// The answer is what the browser needs to post the manifest to GitHub: the
/// page to post it to, the state of the step and the manifest itself. The
/// App is made with the permissions Oxploy needs, is told of pushes and pull
/// requests at the panel's webhook, and sends the browser back to the
/// callback and then to the installation page of this panel.
///
/// The `github_url` given is written to the provider's account in one
/// transaction that locks the provider's row first (GIT-032). A provider
/// deleted by then answers `404`, and nothing is written.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/github/{id}/manifest",
    operation_id = "github_manifest_start_manifest",
    tag = "github_manifest",
    params(("id" = String, Path)),
    request_body = StartManifestRequest,
    responses((status = OK, body = ManifestStart)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start_manifest(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StartManifestRequest>,
) -> Result<Json<ManifestStart>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;
    github_provider_of(&state, &auth, &id).await?;
    require_data_key(&state)?;

    // One transaction, and the provider's row is locked first: no account is
    // made for a provider that was deleted since it was read, whose delete
    // took the accounts it held with it.
    let tx = state.db.begin().await?;
    let Some(held) = held_provider(&tx, &id).await? else {
        return Err(ApiError::NotFound(format!(
            "git provider {id} not found: it was deleted while this request was answered, so \
             nothing was written and no App was made"
        )));
    };
    // The kind was read before the lock was taken, and it changes while the
    // request waits for it where the provider holds no account, so it is read
    // again under the lock, as to make an account.
    require_github_provider(&held, &auth)?;
    let account = account_of(&tx, &held.git_provider_id).await?;
    refuse_app_already_held(&account)?;
    let account = account_on_github(&tx, &held, account, body.github_url.as_deref()).await?;
    tx.commit().await?;
    let api_base = api_base_of(&account);

    let panel = state.config.admin_url().trim_end_matches('/');
    let default_permissions: BTreeMap<&str, &str> = REQUIRED_PERMISSIONS.into_iter().collect();
    let manifest = serde_json::json!({
        "name": body.name.unwrap_or(held.name),
        "url": panel,
        "hook_attributes": {
            "url": format!("{panel}/api/v1/github/webhook"),
            "active": true,
        },
        "redirect_url": format!("{panel}/api/v1/github/manifest/{id}/callback"),
        "setup_url": format!("{panel}/api/v1/github/manifest/{id}/installed"),
        "setup_on_update": true,
        "public": false,
        "default_permissions": default_permissions,
        "default_events": ["push", "pull_request"],
    });
    let state_token = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        manifest_step(&id),
        Some(auth.user_id()),
    ));

    Ok(Json(ManifestStart {
        url: github_app::manifest_post_url(&api_base, &state_token),
        state: state_token,
        manifest,
    }))
}

/// Query parameters of the callback that makes the App.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ManifestCallbackQuery {
    /// The code GitHub sends in place of the App it made of the manifest.
    pub code: String,
    /// The state the manifest was posted with.
    pub state: String,
}

/// The answer of the callback that makes the App.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ManifestMade {
    /// Whether the App is made and stored.
    pub ok: bool,
    /// The provider the App is stored for.
    pub provider_id: String,
    /// The GitHub account that holds the App.
    pub github_id: String,
    /// The App, as GitHub numbers it.
    pub app_id: i64,
    /// The App's slug, which names it in the pages of GitHub.
    pub app_slug: String,
    /// Where the App is installed: the page of GitHub that asks on which
    /// account. The App deploys nothing until it is installed.
    pub install_url: String,
    /// What to do next, in a sentence.
    pub message: String,
}

/// The callback GitHub sends the browser to with the code (GIT-010).
///
/// The state is checked first: it must have been issued for this provider,
/// this step and the member who asks. Then the code is exchanged for the
/// App, and its id, its private key and the secret of its webhook are stored,
/// the secrets encrypted under the data key. The answer leads to the page
/// where the App is installed.
///
/// GitHub is asked with the row of the provider unlocked, and the App is
/// stored in one transaction that locks it first (GIT-032). A provider
/// deleted while GitHub was asked answers `404`: its delete took the
/// accounts it held, and nothing is written, so the App is made on GitHub
/// and stored nowhere.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/manifest/{id}/callback",
    operation_id = "github_manifest_manifest_callback",
    tag = "github_manifest",
    params(("id" = String, Path), ManifestCallbackQuery),
    responses((status = OK, body = ManifestMade)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn manifest_callback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ManifestCallbackQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    verify_step(&query.state, &manifest_step(&id), &auth)?;
    let provider = github_provider_of(&state, &auth, &id).await?;
    require_data_key(&state)?;
    let code = manifest_code(&query.code)?;
    let account = account_of(&state.db, &provider.git_provider_id).await?;
    refuse_app_already_held(&account)?;
    let api_base = api_base_of(&account);

    let app = github_app::convert_manifest_code(&api_base, code).await.map_err(|error| {
        tracing::warn!(
            provider = %provider.git_provider_id,
            error = %error,
            "GitHub gave no App for the manifest code"
        );
        ApiError::Upstream(format!("GitHub gave no App for the code: {error}"))
    })?;
    let app_id = i32::try_from(app.id)
        .map_err(|_| ApiError::Upstream("GitHub gave an App id that does not fit".to_owned()))?;
    let Some(webhook_secret) = app.webhook_secret.as_deref() else {
        return Err(ApiError::Upstream(
            "GitHub made the App but sent no webhook secret, so its webhooks could not be told \
             from any other request; make the App again"
                .to_owned(),
        ));
    };
    let sealed =
        [seal(&state, &app.client_secret)?, seal(&state, &app.pem)?, seal(&state, webhook_secret)?];

    // One transaction, and the provider's row is locked first: the provider
    // may have been deleted while GitHub was asked, and the account it held
    // went with it. The account is read again under the lock, so an App
    // stored meanwhile, by a callback sent twice, is not overwritten.
    let tx = state.db.begin().await?;
    let Some(held) = held_provider(&tx, &id).await? else {
        tracing::warn!(
            provider = %id,
            app_id,
            "a GitHub App was made from a manifest, but its provider is gone: the App is stored \
             nowhere"
        );
        return Err(app_stored_nowhere(&id));
    };
    // The kind was read before the lock was taken, and it changes while the
    // request waits for it where the provider holds no account, so it is read
    // again under the lock, as to make an account.
    require_github_provider(&held, &auth)?;
    let account = account_of(&tx, &held.git_provider_id).await?;
    refuse_app_already_held(&account)?;
    let github_id = store_app(&tx, &held, account, &app, app_id, sealed).await?;
    tx.commit().await?;

    let install_state = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        install_step(&id),
        Some(auth.user_id()),
    ));
    tracing::info!(provider = %id, app_id, "a GitHub App was made from a manifest and stored");

    if wants_html(&headers) {
        return Ok(git_providers_redirect(&state));
    }
    Ok(Json(ManifestMade {
        ok: true,
        provider_id: id,
        github_id,
        app_id: app.id,
        install_url: github_app::install_url(&api_base, &app.slug, &install_state),
        app_slug: app.slug,
        message: "The GitHub App is made. Install it on the account that holds the repositories \
                  to deploy."
            .to_owned(),
    })
    .into_response())
}

/// The answer that leads to the installation page.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ManifestInstall {
    /// Where the App is installed: the page of GitHub that asks on which
    /// account. GitHub sends the browser back with the installation.
    pub install_url: String,
    /// The installation already on the account, when it has one. The page
    /// then says so and changes nothing.
    pub installation_id: Option<String>,
}

/// Lead the browser to install the App of a provider (GIT-010).
///
/// The callback that makes the App answers the same page; this is for a
/// member who left it without installing, or whose installation has to be
/// made again.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/{id}/manifest/install",
    operation_id = "github_manifest_install_url",
    tag = "github_manifest",
    params(("id" = String, Path)),
    responses((status = OK, body = ManifestInstall)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn install_url(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ManifestInstall>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = github_provider_of(&state, &auth, &id).await?;
    let Some(account) = account_of(&state.db, &provider.git_provider_id).await? else {
        return Err(ApiError::NotFound(
            "the provider has no GitHub App to install: make one first".to_owned(),
        ));
    };
    let Some(slug) = account.github_app_name.as_deref().filter(|slug| !slug.is_empty()) else {
        return Err(ApiError::Conflict(
            "the account does not say which GitHub App it is for, so there is no page to install \
             it from"
                .to_owned(),
        ));
    };
    let state_token = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        install_step(&id),
        Some(auth.user_id()),
    ));

    let install_url =
        github_app::install_url(github_app::api_base_of(&account.github_url), slug, &state_token);
    Ok(Json(ManifestInstall { install_url, installation_id: account.github_installation_id }))
}

/// Query parameters of the callback that tells of the installation.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ManifestInstalledQuery {
    /// The installation, as GitHub numbers it.
    pub installation_id: String,
    /// `install` when the App was installed now, `update` when GitHub tells
    /// of a change to an installation.
    pub setup_action: String,
    /// The state the installation was started with. GitHub sends none when
    /// it tells of a change to an installation that was not started from
    /// here.
    #[serde(default)]
    pub state: Option<String>,
}

/// The answer of the callback that tells of the installation.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ManifestInstalled {
    /// Whether the installation is on the provider's GitHub App.
    pub ok: bool,
    /// The provider whose App is installed.
    pub provider_id: String,
    /// The installation, as GitHub numbers it.
    pub installation_id: String,
    /// `install` or `update`, as GitHub says.
    pub setup_action: String,
    /// The account the App was installed on. Only an installation made now
    /// tells of it.
    pub account_login: Option<String>,
    /// The permissions Oxploy needs that the App lacked when they were read
    /// after the installation.
    pub missing_permissions: Option<Vec<String>>,
    /// Why they could not be read after the installation, when they could not.
    pub permissions_error: Option<String>,
}

/// The callback GitHub sends the browser to after the installation (GIT-010).
///
/// The installation id arrives in a request anyone can send, so it is
/// written only when the state of the install step holds and GitHub, asked
/// as the App, says the installation is of this App. What the App may do is
/// read from GitHub as well, so the answer says which permissions Oxploy
/// needs that it lacks. Both are written in one transaction under the lock of
/// the provider's row: one gone, or holding another App, by then writes
/// nothing, and a provider gone answers `404` (GIT-036).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/manifest/{id}/installed",
    operation_id = "github_manifest_manifest_installed",
    tag = "github_manifest",
    params(("id" = String, Path), ManifestInstalledQuery),
    responses((status = OK, body = ManifestInstalled)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn manifest_installed(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ManifestInstalledQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    if !matches!(query.setup_action.as_str(), "install" | "update") {
        return Err(ApiError::BadRequest("setup_action must be install or update".to_owned()));
    }
    let installation = installation_id_of(&query.installation_id)?;
    let Some(state_token) = query.state.as_deref().filter(|token| !token.is_empty()) else {
        // GitHub tells of a change to an installation it already knew. The
        // installation is on the account already: there is nothing to write.
        if query.setup_action != "update" {
            return Err(state_mismatch());
        }
        let provider = git_provider::provider_for_use(&state.db, &auth, &id).await?;
        let account = github::Entity::find()
            .filter(github::Column::GithubInstallationId.eq(query.installation_id.as_str()))
            .one(&state.db)
            .await?
            .filter(|account| account.git_provider_id == provider.git_provider_id);
        let Some(account) = account else {
            return Err(ApiError::NotFound(format!(
                "no GitHub App of this provider is installed as {}",
                query.installation_id
            )));
        };
        if wants_html(&headers) {
            return Ok(git_providers_redirect(&state));
        }
        return Ok(Json(ManifestInstalled {
            ok: true,
            provider_id: id,
            installation_id: query.installation_id,
            setup_action: "update".to_owned(),
            account_login: None,
            missing_permissions: stored_missing(&account),
            permissions_error: account.github_permissions_sync_error,
        })
        .into_response());
    };

    verify_step(state_token, &install_step(&id), &auth)?;
    let provider = github_provider_of(&state, &auth, &id).await?;
    let Some(account) = account_of(&state.db, &provider.git_provider_id).await? else {
        return Err(no_app_to_install());
    };
    let (Some(app_id), Some(key)) =
        (account.github_app_id, private_key_of(state.encryption_key.as_deref(), &account)?)
    else {
        return Err(no_app_to_install());
    };
    let api_base = github_app::api_base_of(&account.github_url).to_owned();
    let read = github_app::installation_of_app(&api_base, i64::from(app_id), &key, installation)
        .await
        .map_err(|error| {
            tracing::warn!(
                provider = %provider.git_provider_id,
                error = %error,
                "GitHub told nothing of the installation"
            );
            ApiError::Upstream(format!("GitHub told nothing of the installation: {error}"))
        })?;
    if read.app_id != i64::from(app_id) {
        return Err(ApiError::Forbidden(
            "the installation is of another GitHub App, so it was not written".to_owned(),
        ));
    }
    let permissions = oxploy_jobs::github_app::read_of(&account, &key).await;

    let tx = state.db.begin().await?;
    let Some(held) = held_provider(&tx, &id).await? else {
        tracing::warn!(
            provider = %id,
            installation,
            "a GitHub App was installed, but its provider is gone: the installation is stored \
             nowhere"
        );
        return Err(installation_stored_nowhere(&id));
    };
    require_github_provider(&held, &auth)?;
    let account = account_of(&tx, &held.git_provider_id)
        .await?
        .filter(|account| account.github_app_id == Some(app_id))
        .ok_or_else(app_replaced_meanwhile)?;
    let mut active: github::ActiveModel = account.into();
    active.github_installation_id = Set(Some(query.installation_id.clone()));
    let account = active.update(&tx).await.map_err(|error| match error {
        sea_orm::DbErr::RecordNotUpdated => no_app_to_install(),
        error => ApiError::from(error),
    })?;
    let (missing_permissions, permissions_error) =
        match oxploy_jobs::github_app::write_reading(&tx, &account, permissions).await {
            Ok(missing) => (Some(missing), None),
            Err(reason) => (None, Some(reason)),
        };
    tx.commit().await?;
    tracing::info!(provider = %id, installation, "a GitHub App was installed");

    if wants_html(&headers) {
        return Ok(git_providers_redirect(&state));
    }
    Ok(Json(ManifestInstalled {
        ok: true,
        provider_id: id,
        installation_id: query.installation_id,
        setup_action: query.setup_action,
        account_login: Some(read.account_login),
        missing_permissions,
        permissions_error,
    })
    .into_response())
}

/// The answer when there is no App whose installation could be written.
fn no_app_to_install() -> ApiError {
    ApiError::Conflict(
        "the provider has no GitHub App to install, or no private key to ask GitHub with: make \
         one first"
            .to_owned(),
    )
}

fn app_replaced_meanwhile() -> ApiError {
    ApiError::Conflict(
        "the GitHub App of the provider changed while GitHub was asked: the installation is of \
         the App the account held before, so it was not written. Install the App it holds now"
            .to_owned(),
    )
}

fn installation_stored_nowhere(id: &str) -> ApiError {
    ApiError::NotFound(format!(
        "git provider {id} not found: it was deleted while GitHub was asked about the \
         installation. The App is installed on GitHub, but the provider that held its key is \
         gone, so nothing deploys with it here; make another provider for a new App"
    ))
}

/// The answer of `GET /github/{id}/permissions`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GitHubAppPermissions {
    /// The provider whose App this is about.
    pub provider_id: String,
    /// The GitHub App, as GitHub numbers it, when the provider has one.
    pub app_id: Option<i64>,
    /// What Oxploy needs of the App, each as GitHub names it.
    pub required_permissions: Vec<String>,
    /// What the App may do, as GitHub last said: each permission to its level.
    pub permissions: Option<serde_json::Value>,
    /// The events the App is told of, as GitHub last said.
    pub events: Option<serde_json::Value>,
    /// The permissions in `required_permissions` that the App lacked at the
    /// last reading. Only a reading that succeeded has it.
    pub missing_permissions: Option<Vec<String>>,
    /// When the last reading succeeded (RFC 3339).
    pub synced_at: Option<String>,
    /// Why the last reading failed, when it did. The other fields then hold
    /// what the reading before wrote.
    pub error: Option<String>,
    /// Whether the App had every permission Oxploy needs at the last
    /// reading. `false` when no reading succeeded yet.
    pub ok: bool,
}

/// What GitHub says a provider's GitHub App may do, as the periodic sync
/// last read it (GIT-016).
///
/// A periodic job reads the permissions of every App and flags here the ones
/// Oxploy needs that it lacks; nothing is asked of GitHub by this route.
/// The caller may ask only for a provider they may use, as for its branches.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/{id}/permissions",
    operation_id = "github_manifest_app_permissions",
    tag = "github_manifest",
    params(("id" = String, Path)),
    responses((status = OK, body = GitHubAppPermissions)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn app_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitHubAppPermissions>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = git_provider::provider_for_use(&state.db, &auth, &id).await?;
    if !matches!(provider.provider_type, GitProviderType::Github) {
        return Err(ApiError::BadRequest("Provider is not a GitHub provider".to_owned()));
    }
    let account = account_of(&state.db, &provider.git_provider_id).await?;

    let missing = account.as_ref().and_then(stored_missing);
    Ok(Json(GitHubAppPermissions {
        ok: missing.as_ref().is_some_and(Vec::is_empty)
            && account
                .as_ref()
                .is_none_or(|account| account.github_permissions_sync_error.is_none()),
        provider_id: id,
        app_id: account.as_ref().and_then(|account| account.github_app_id).map(i64::from),
        required_permissions: REQUIRED_PERMISSIONS
            .iter()
            .map(|(name, level)| format!("{name}: {level}"))
            .collect(),
        permissions: account
            .as_ref()
            .and_then(|account| stored_json(account.github_app_permissions.as_deref())),
        events: account
            .as_ref()
            .and_then(|account| stored_json(account.github_app_events.as_deref())),
        missing_permissions: missing,
        synced_at: account
            .as_ref()
            .and_then(|account| account.github_permissions_synced_at.clone()),
        error: account.as_ref().and_then(|account| account.github_permissions_sync_error.clone()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wants_html_only_for_a_browser_navigation() {
        // P17.S19: GitHub's browser navigation asks for HTML; an API client
        // that asks for JSON (or nothing) keeps the JSON answer.
        let mut browser = HeaderMap::new();
        browser.insert(header::ACCEPT, HeaderValue::from_static("text/html,application/xhtml+xml"));
        assert!(wants_html(&browser));
        let mut api = HeaderMap::new();
        api.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        assert!(!wants_html(&api));
        assert!(!wants_html(&HeaderMap::new()));
    }
}
