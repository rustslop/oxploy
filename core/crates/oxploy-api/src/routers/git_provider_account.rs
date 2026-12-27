//! The account of a git provider (P10.S06, GIT-022).
//!
//! A git provider made through `POST /git-providers` is a name and a kind.
//! Its account is the row of `github`, `gitlab`, `gitea` or `bitbucket` that
//! says where the host is and how Oxploy speaks to it. The routes here make
//! that row, answer it, change it and take it away, under
//! `/{host}/{id}/account`, where `{id}` is the git provider and `{host}` one
//! of `github`, `gitlab`, `gitea` and `bitbucket`.
//!
//! Every secret a request gives is stored encrypted under `OXPLOY_DATA_KEY`,
//! and with no key nothing is stored: the answer is `503`. The secrets are
//! the secret of an OAuth application (GitLab, Gitea), an app password and an
//! API token (Bitbucket), and the private key and the webhook secret of a
//! GitHub App. A value stored before these routes, in the clear, reads back
//! as it is.
//!
//! An account is answered with its secrets masked, as fields that say whether
//! one is stored, to the member who made the provider as to everyone else.
//! Only that member and an admin may write it.

#![allow(missing_docs, missing_debug_implementations, clippy::option_option)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider;
use crate::state::AppState;
use axum::{
    Json,
    extract::{OriginalUri, Path, Query, State},
    http::StatusCode,
};
use oxploy_domain::id::{AzureDevopsId, BitbucketId, GiteaId, GithubId, GitlabId};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_infra::db::entities::{azure_devops, bitbucket};
use oxploy_infra::db::entities::{gitea, github, gitlab};
use oxploy_providers::bitbucket::BitbucketClient;
use sea_orm::{ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::future::Future;
use tracing::instrument;

// ---------------------------------------------------------------------------
// The hosts
// ---------------------------------------------------------------------------

/// The hosts an account can be with, as the account routes name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    /// GitHub, as a GitHub App.
    Github,
    /// GitLab.
    Gitlab,
    /// Gitea.
    Gitea,
    /// Bitbucket Cloud.
    Bitbucket,
    /// Azure DevOps Services or Server.
    Azure,
}

impl Host {
    /// The host a route names. `None` for any other word.
    fn parse(name: &str) -> Option<Self> {
        match name {
            "github" => Some(Self::Github),
            "gitlab" => Some(Self::Gitlab),
            "gitea" => Some(Self::Gitea),
            "bitbucket" => Some(Self::Bitbucket),
            "azure" => Some(Self::Azure),
            _ => None,
        }
    }

    /// The kind of git provider that holds an account of this host.
    fn provider_type(self) -> GitProviderType {
        match self {
            Self::Github => GitProviderType::Github,
            Self::Gitlab => GitProviderType::Gitlab,
            Self::Gitea => GitProviderType::Gitea,
            Self::Bitbucket => GitProviderType::Bitbucket,
            Self::Azure => GitProviderType::Azure,
        }
    }

    /// The host as a route and an answer write it.
    fn name(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Gitea => "gitea",
            Self::Bitbucket => "bitbucket",
            Self::Azure => "azure",
        }
    }

    /// The host as a message names it.
    fn label(self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitlab => "GitLab",
            Self::Gitea => "Gitea",
            Self::Bitbucket => "Bitbucket",
            Self::Azure => "Azure DevOps",
        }
    }

    fn wrong_kind(self) -> ApiError {
        ApiError::BadRequest(format!("Provider is not a {} provider", self.label()))
    }

    fn no_account(self) -> ApiError {
        ApiError::NotFound(format!("the provider has no {} account", self.label()))
    }

    fn not_read(self, error: sea_orm::DbErr) -> ApiError {
        ApiError::Internal(format!(
            "the {} account of the provider could not be read: {error}",
            self.name()
        ))
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// A field of an account request as it comes: left out, it keeps the value
/// stored (and leaves a new account without one); `null` takes the value
/// away; a value sets it.
type Patch<T> = Option<Option<T>>;

/// Deserialize a field that may be left out, be `null`, or hold a value.
fn nullable<'de, D, T>(deserializer: D) -> Result<Patch<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `POST` and `PATCH /gitlab/{id}/account`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitlabAccountRequest {
    /// Where the GitLab instance is, as `https://gitlab.example.com`. Required
    /// to make the account. Changing it takes the tokens stored away: they
    /// were given by another instance.
    #[serde(default, deserialize_with = "nullable")]
    pub gitlab_url: Patch<String>,
    /// Where the instance is reached from the panel's own network, when that
    /// differs from where it is for a browser.
    #[serde(default, deserialize_with = "nullable")]
    pub gitlab_internal_url: Patch<String>,
    /// The id GitLab gives the OAuth application (Application ID). Changing it
    /// takes the tokens stored away: they were given to another application.
    #[serde(default, deserialize_with = "nullable")]
    pub application_id: Patch<String>,
    /// The secret of that application (Secret). Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub secret: Patch<String>,
}

/// `POST` and `PATCH /gitea/{id}/account`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiteaAccountRequest {
    /// Where the Gitea instance is, as `https://gitea.example.com`. Required
    /// to make the account. Changing it takes the tokens stored away: they
    /// were given by another instance.
    #[serde(default, deserialize_with = "nullable")]
    pub gitea_url: Patch<String>,
    /// Where the instance is reached from the panel's own network, when that
    /// differs from where it is for a browser.
    #[serde(default, deserialize_with = "nullable")]
    pub gitea_internal_url: Patch<String>,
    /// The id Gitea gives the OAuth application (Client ID). Changing it takes
    /// the tokens stored away: they were given to another application.
    #[serde(default, deserialize_with = "nullable")]
    pub client_id: Patch<String>,
    /// The secret of that application (Client Secret). Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub client_secret: Patch<String>,
}

/// `POST` and `PATCH /bitbucket/{id}/account`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BitbucketAccountRequest {
    /// The Bitbucket username an app password is for.
    #[serde(default, deserialize_with = "nullable")]
    pub bitbucket_username: Patch<String>,
    /// The workspace whose repositories are listed, when the account may read
    /// more than its own.
    #[serde(default, deserialize_with = "nullable")]
    pub bitbucket_workspace_name: Patch<String>,
    /// An API token of the account, which Bitbucket Cloud asks for in place
    /// of an app password. It is preferred over the app password. Stored
    /// encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub api_token: Patch<String>,
    /// An app password of the account, with its username. Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub app_password: Patch<String>,
}

/// `POST` and `PATCH /github/{id}/account`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubAccountRequest {
    /// The GitHub App, as GitHub numbers it. Required to make the account.
    #[serde(default, deserialize_with = "nullable")]
    pub github_app_id: Patch<i64>,
    /// The installation of the App, as GitHub numbers it. Without it the
    /// account is not configured: an App deploys nothing until it is installed.
    #[serde(default, deserialize_with = "nullable")]
    pub github_installation_id: Patch<String>,
    /// The API of the GitHub the App is on: left out, empty or
    /// `https://github.com` for GitHub's own; on GitHub Enterprise the API
    /// base, as `https://github.example.com/api/v3`.
    #[serde(default, deserialize_with = "nullable")]
    pub github_url: Patch<String>,
    /// The private key of the App, the PEM GitHub gives for it. Required to
    /// make the account. Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub github_private_key: Patch<String>,
    /// The secret the webhooks of the App are signed with. Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub github_webhook_secret: Patch<String>,
}

/// `DELETE /{host}/{id}/account?confirm=true`.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DeleteAccountQuery {
    /// That the account is to go, credentials and all. The applications and
    /// composes that name it clone without its credentials from then on.
    pub confirm: Option<bool>,
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// The largest a secret other than a private key may be.
const MAX_SECRET_CHARS: usize = 4096;

/// The largest a private key may be, in bytes.
const MAX_KEY_BYTES: usize = 64 * 1024;

/// The largest an id, a username or an application id may be.
const MAX_PLAIN_CHARS: usize = 512;

/// The pages of GitHub itself, which name GitHub's own API as no other URL does.
const GITHUB_ITSELF: &str = "https://github.com";

fn refused(field: &str, reason: impl Into<String>) -> ApiError {
    ApiError::Validation { fields: [(field.to_owned(), vec![reason.into()])].into() }
}

fn cannot_go(field: &str, host: Host) -> ApiError {
    refused(
        field,
        format!(
            "{field} cannot be taken away from a {} account: give a value, or leave the field \
             out to keep the one stored",
            host.label()
        ),
    )
}

fn missing(field: &str, host: Host) -> ApiError {
    refused(field, format!("{field} is required to make a {} account", host.label()))
}

/// An `http` or `https` URL that carries no user and password, as the host of
/// an account is named, without its trailing slash.
fn http_url(field: &str, value: &str) -> Result<String, ApiError> {
    let invalid = || {
        refused(
            field,
            format!("{field} must be an http or https URL, with no user and password in it"),
        )
    };
    let url = url::Url::parse(value.trim()).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// The `github_url` stored for the GitHub a request names: empty where it
/// names the pages of GitHub itself, which stand for GitHub's own API.
pub(crate) fn github_url_of(value: &str) -> Result<String, ApiError> {
    let url = http_url("github_url", value)?;
    Ok(if url == GITHUB_ITSELF { String::new() } else { url })
}

/// An id, a username or an application id: a word of at most
/// [`MAX_PLAIN_CHARS`], with no control character in it.
fn plain_word(field: &str, value: &str) -> Result<String, ApiError> {
    (value.len() <= MAX_PLAIN_CHARS && !value.chars().any(char::is_control))
        .then(|| value.trim().to_owned())
        .ok_or_else(|| {
            refused(
                field,
                format!(
                    "{field} must be at most {MAX_PLAIN_CHARS} characters, with no control \
                     character"
                ),
            )
        })
}

/// A secret other than a private key: no longer than [`MAX_SECRET_CHARS`]
/// and with no control character in it.
fn secret_word(field: &str, value: &str) -> Result<String, ApiError> {
    (value.len() <= MAX_SECRET_CHARS && !value.chars().any(char::is_control))
        .then(|| value.trim().to_owned())
        .ok_or_else(|| {
            refused(
                field,
                format!(
                    "{field} must be at most {MAX_SECRET_CHARS} characters, with no control \
                     character"
                ),
            )
        })
}

/// Store a secret under the data key, as `enc:` and the ciphertext.
///
/// Without `OXPLOY_DATA_KEY` there is nothing to encrypt with, and a secret
/// in the clear is what the rule on secrets forbids, so the answer is `503`
/// and nothing is stored, as for a manual webhook secret (P10.S04).
fn seal(state: &AppState, field: &str, secret: &str) -> Result<String, ApiError> {
    let Some(key) = state.encryption_key.as_deref() else {
        return Err(ApiError::Unavailable(format!(
            "OXPLOY_DATA_KEY is not configured or invalid: the {field} of the account is not \
             stored unencrypted. Set it to a 32-byte hex AES-256 key (see docs/configuration.md) \
             and restart the server."
        )));
    };
    crypto::encrypt_value(Some(key), secret).map_err(ApiError::from)
}

/// The installation of a GitHub App, as GitHub numbers it.
fn installation_id(value: &str) -> Result<String, ApiError> {
    value.parse::<u64>().ok().filter(|id| *id > 0).map(|_| value.to_owned()).ok_or_else(|| {
        refused(
            "github_installation_id",
            "github_installation_id must be the number GitHub gives the installation",
        )
    })
}

/// The App, as GitHub numbers it, where it fits the column that keeps it.
fn app_id_of(value: i64) -> Result<i32, ApiError> {
    i32::try_from(value)
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| refused("github_app_id", "github_app_id must be a positive number"))
}

/// The private key of a GitHub App: the PEM of an RSA key, which an App is
/// signed as itself with. `app_id` is the App the key is for.
fn app_private_key(app_id: i64, value: &str) -> Result<String, ApiError> {
    let not_a_key = |reason: String| {
        refused(
            "github_private_key",
            format!("github_private_key is not the private key of a GitHub App: {reason}"),
        )
    };
    if value.len() > MAX_KEY_BYTES {
        return Err(not_a_key(format!("it is larger than {MAX_KEY_BYTES} bytes")));
    }
    oxploy_providers::GitHubClient::new_app(app_id, value).map_err(|e| not_a_key(e.to_string()))?;
    Ok(value.to_owned())
}

/// The value a request gives, trimmed: `None` when it takes the value away,
/// as `null` and a blank value do.
fn set_to(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|value| !value.is_empty())
}

/// The value of a field a new account cannot be made without, as the request
/// gives it: the value, `None` when the field is left out, and an error when
/// it is `null` or blank.
fn kept<T>(patch: Patch<T>, field: &str, host: Host, making: bool) -> Result<Option<T>, ApiError> {
    match patch {
        None if making => Err(missing(field, host)),
        None => Ok(None),
        Some(Some(value)) => Ok(Some(value)),
        Some(None) => Err(cannot_go(field, host)),
    }
}

/// Write a field of a request to a column, each value through `make`. A field
/// left out keeps the column as it is; `null` and a blank value empty it.
///
/// `held` is the value the column holds on the account a `PATCH` was read as,
/// taken from that account and not from an `Unchanged` value of the active
/// model, which is sea-orm's to give or to leave out (GIT-037). `None` on a
/// new account, which holds none. The answer says whether the column ends with
/// another value than that one, which on a new account it never did.
fn assign(
    column: &mut ActiveValue<Option<String>>,
    held: Option<&Option<String>>,
    patch: Patch<String>,
    make: &impl Fn(&str) -> Result<String, ApiError>,
) -> Result<bool, ApiError> {
    let Some(value) = patch else { return Ok(false) };
    let next = set_to(&value).map(make).transpose()?;
    let changed = held.is_some_and(|held| held.as_deref() != next.as_deref());
    *column = Set(next);
    Ok(changed)
}

/// Take the OAuth tokens of an account away.
macro_rules! take_tokens {
    ($active:expr) => {
        $active.access_token = Set(None);
        $active.refresh_token = Set(None);
        $active.expires_at = Set(None);
    };
}

/// Write `req` to the GitLab account `active` stands for: the stored account
/// `held`, or a new one when `held` is `None`. What the account holds is read
/// from `held` and never from an `Unchanged` value, so that a `PATCH` that
/// changes `application_id` takes the tokens of the old OAuth application away
/// however sea-orm turned the account into an active model (GIT-037).
fn write_gitlab(
    active: &mut gitlab::ActiveModel,
    held: Option<&gitlab::Model>,
    req: GitlabAccountRequest,
    state: &AppState,
) -> Result<(), ApiError> {
    let host = Host::Gitlab;
    let making = held.is_none();
    let other_instance = if let Some(given) = kept(req.gitlab_url, "gitlab_url", host, making)? {
        let given = given.trim();
        if given.is_empty() {
            return Err(cannot_go("gitlab_url", host));
        }
        let url = http_url("gitlab_url", given)?;
        active.gitlab_url = Set(url.clone());
        held.is_some_and(|held| held.gitlab_url != url)
    } else {
        false
    };
    assign(
        &mut active.gitlab_internal_url,
        held.map(|held| &held.gitlab_internal_url),
        req.gitlab_internal_url,
        &|value| http_url("gitlab_internal_url", value),
    )?;
    let other_application = assign(
        &mut active.application_id,
        held.map(|held| &held.application_id),
        req.application_id,
        &|value| plain_word("application_id", value),
    )?;
    assign(&mut active.secret, held.map(|held| &held.secret), req.secret, &|value| {
        seal(state, "secret", &secret_word("secret", value)?)
    })?;
    // The tokens were given by one instance to one application: for another
    // they are good for nothing, and are not sent there.
    if other_instance || other_application {
        take_tokens!(active);
    }
    Ok(())
}

/// Write `req` to the Gitea account `active` stands for, as
/// [`write_gitlab`] does for GitLab.
fn write_gitea(
    active: &mut gitea::ActiveModel,
    held: Option<&gitea::Model>,
    req: GiteaAccountRequest,
    state: &AppState,
) -> Result<(), ApiError> {
    let host = Host::Gitea;
    let making = held.is_none();
    let other_instance = if let Some(given) = kept(req.gitea_url, "gitea_url", host, making)? {
        let given = given.trim();
        if given.is_empty() {
            return Err(cannot_go("gitea_url", host));
        }
        let url = http_url("gitea_url", given)?;
        active.gitea_url = Set(url.clone());
        held.is_some_and(|held| held.gitea_url != url)
    } else {
        false
    };
    assign(
        &mut active.gitea_internal_url,
        held.map(|held| &held.gitea_internal_url),
        req.gitea_internal_url,
        &|value| http_url("gitea_internal_url", value),
    )?;
    let other_application =
        assign(&mut active.client_id, held.map(|held| &held.client_id), req.client_id, &|value| {
            plain_word("client_id", value)
        })?;
    assign(
        &mut active.client_secret,
        held.map(|held| &held.client_secret),
        req.client_secret,
        &|value| seal(state, "client_secret", &secret_word("client_secret", value)?),
    )?;
    if other_instance || other_application {
        take_tokens!(active);
    }
    Ok(())
}

/// Write `req` to the Bitbucket account `active` stands for: the stored
/// account `held`, or a new one when `held` is `None`.
fn write_bitbucket(
    active: &mut bitbucket::ActiveModel,
    held: Option<&bitbucket::Model>,
    req: BitbucketAccountRequest,
    state: &AppState,
) -> Result<(), ApiError> {
    assign(
        &mut active.bitbucket_username,
        held.map(|held| &held.bitbucket_username),
        req.bitbucket_username,
        &|value| plain_word("bitbucket_username", value),
    )?;
    assign(
        &mut active.bitbucket_workspace_name,
        held.map(|held| &held.bitbucket_workspace_name),
        req.bitbucket_workspace_name,
        &|value| plain_word("bitbucket_workspace_name", value),
    )?;
    assign(&mut active.api_token, held.map(|held| &held.api_token), req.api_token, &|value| {
        seal(state, "api_token", &secret_word("api_token", value)?)
    })?;
    assign(
        &mut active.app_password,
        held.map(|held| &held.app_password),
        req.app_password,
        &|value| seal(state, "app_password", &secret_word("app_password", value)?),
    )?;
    let password = set_to(active.app_password.as_ref()).is_some();
    let username = set_to(active.bitbucket_username.as_ref()).is_some();
    if password && !username {
        return Err(refused(
            "bitbucket_username",
            "an app password is used with the Bitbucket username it was made for: give \
             bitbucket_username as well",
        ));
    }
    Ok(())
}

fn write_azure(
    active: &mut azure_devops::ActiveModel,
    held: Option<&azure_devops::Model>,
    req: AzureAccountRequest,
    state: &AppState,
) -> Result<(), ApiError> {
    let mut other_instance = false;
    if let Some(given) =
        kept(req.organization_url, "organization_url", Host::Azure, held.is_none())?
    {
        let url = http_url("organization_url", &given)?;
        oxploy_infra::outbound::check_url(&url)
            .map_err(|why| refused("organization_url", why.to_string()))?;
        other_instance = held.is_some_and(|held| held.organization_url != url);
        active.organization_url = Set(url);
    }
    let new_token = req.token.is_some();
    assign(&mut active.token, held.map(|held| &held.token), req.token, &|value| {
        seal(state, "token", &secret_word("token", value)?)
    })?;
    assign(
        &mut active.webhook_secret,
        held.map(|held| &held.webhook_secret),
        req.webhook_secret,
        &|value| {
            if !(8..=256).contains(&value.chars().count()) {
                return Err(refused(
                    "webhook_secret",
                    "webhook_secret must be 8 to 256 characters",
                ));
            }
            seal(state, "webhook_secret", value)
        },
    )?;
    if other_instance && !new_token {
        active.token = Set(None);
    }
    Ok(())
}

/// Write `req` to the GitHub account `active` stands for: the stored account
/// `held`, or a new one when `held` is `None`. The App id the account holds is
/// read from `held` and never from an `Unchanged` value, so that a `PATCH` which
/// sends that very id keeps the readings of its permissions however sea-orm
/// turned the account into an active model (GIT-037).
fn write_github(
    active: &mut github::ActiveModel,
    held: Option<&github::Model>,
    req: GithubAccountRequest,
    state: &AppState,
) -> Result<(), ApiError> {
    let host = Host::Github;
    let making = held.is_none();
    let held_app_id = held.and_then(|held| held.github_app_id);
    let app_id =
        kept(req.github_app_id, "github_app_id", host, making)?.map(app_id_of).transpose()?;
    // What another App may do is not what the App stored may do: the last
    // reading of it describes the App whose id was there.
    if app_id.is_some_and(|app_id| Some(app_id) != held_app_id) {
        active.github_app_permissions = Set(None);
        active.github_app_events = Set(None);
        active.github_missing_permissions = Set(None);
        active.github_permissions_synced_at = Set(None);
        active.github_permissions_sync_error = Set(None);
    }
    if let Some(app_id) = app_id {
        active.github_app_id = Set(Some(app_id));
    }
    // The private key is checked for the App it will be stored for.
    let key_app_id = i64::from(app_id.or(held_app_id).unwrap_or(1));
    assign(
        &mut active.github_installation_id,
        held.map(|held| &held.github_installation_id),
        req.github_installation_id,
        &|value| installation_id(value),
    )?;
    if let Some(given) = req.github_url {
        active.github_url = Set(match set_to(&given) {
            Some(value) => github_url_of(value)?,
            None => String::new(),
        });
    }
    if let Some(given) = kept(req.github_private_key, "github_private_key", host, making)? {
        let given = given.trim();
        if given.is_empty() {
            return Err(cannot_go("github_private_key", host));
        }
        let key = app_private_key(key_app_id, given)?;
        active.github_private_key = Set(Some(seal(state, "github_private_key", &key)?));
    }
    assign(
        &mut active.github_webhook_secret,
        held.map(|held| &held.github_webhook_secret),
        req.github_webhook_secret,
        &|value| {
            seal(state, "github_webhook_secret", &secret_word("github_webhook_secret", value)?)
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Answers: an account with its secrets masked
// ---------------------------------------------------------------------------

/// `POST` and `PATCH /azure/{id}/account`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AzureAccountRequest {
    /// The organization or collection, as `https://dev.azure.com/organization`
    /// or `https://tfs.example.com/tfs/DefaultCollection`. Required to make the
    /// account. Changing it takes the token stored away unless a new one is
    /// given.
    #[serde(default, deserialize_with = "nullable")]
    pub organization_url: Patch<String>,
    /// A personal access token with the Code (Read) scope. Stored encrypted.
    #[serde(default, deserialize_with = "nullable")]
    pub token: Patch<String>,
    /// The password the push service hooks send, 8 to 256 characters. Stored
    /// encrypted. With none, no push deploys.
    #[serde(default, deserialize_with = "nullable")]
    pub webhook_secret: Patch<String>,
}

/// An account as the account routes answer it. No secret is in any of them:
/// each says whether one is stored.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum AccountResponse {
    /// The GitHub account.
    Github(GithubAccount),
    /// The GitLab account.
    Gitlab(GitlabAccount),
    /// The Gitea account.
    Gitea(GiteaAccount),
    /// The Bitbucket account.
    Bitbucket(BitbucketAccount),
    /// The Azure DevOps account.
    Azure(AzureAccount),
}

/// The Azure DevOps account of a git provider. No secret is in it.
#[derive(Debug, Serialize)]
pub struct AzureAccount {
    /// The git provider.
    pub provider_id: String,
    /// `azure`.
    pub provider_type: String,
    /// The account, as an application names it in `azure_devops_id`.
    pub azure_devops_id: String,
    /// The organization or collection URL.
    pub organization_url: String,
    /// Whether a token is stored.
    pub has_token: bool,
    /// Whether a service hook password is stored.
    pub has_webhook_secret: bool,
    /// Whether the account can be used.
    pub configured: bool,
}

/// The GitHub account of a git provider (GIT-022). No secret is in it.
#[derive(Debug, Serialize)]
pub struct GithubAccount {
    /// The git provider.
    pub provider_id: String,
    /// `github`.
    pub provider_type: String,
    /// The account, as an application names it in `github_id`.
    pub github_id: String,
    /// The App's slug, when the manifest flow made the App.
    pub github_app_name: Option<String>,
    /// The App, as GitHub numbers it.
    pub github_app_id: Option<i64>,
    /// The installation of the App, as GitHub numbers it.
    pub github_installation_id: Option<String>,
    /// The API of the GitHub the App is on: empty for GitHub's own.
    pub github_url: String,
    /// Whether a private key is stored.
    pub has_private_key: bool,
    /// Whether a webhook secret is stored.
    pub has_webhook_secret: bool,
    /// Whether the account can be used: an App id, a private key and an
    /// installation are stored.
    pub configured: bool,
}

/// The GitLab account of a git provider (GIT-022). No secret is in it.
#[derive(Debug, Serialize)]
pub struct GitlabAccount {
    /// The git provider.
    pub provider_id: String,
    /// `gitlab`.
    pub provider_type: String,
    /// The account, as an application names it in `gitlab_id`.
    pub gitlab_id: String,
    /// Where the GitLab instance is.
    pub gitlab_url: String,
    /// Whether the account is reached through another URL from the panel's
    /// own network.
    pub gitlab_internal_url: Option<String>,
    /// The id of the OAuth application, when one is stored.
    pub application_id: Option<String>,
    /// Whether the secret of the OAuth application is stored.
    pub has_secret: bool,
    /// Whether an access token is stored.
    pub has_access_token: bool,
    /// Whether a refresh token is stored.
    pub has_refresh_token: bool,
    /// Whether the account can be used: an access token is stored.
    pub configured: bool,
}

/// The Gitea account of a git provider (GIT-022). No secret is in it.
#[derive(Debug, Serialize)]
pub struct GiteaAccount {
    /// The git provider.
    pub provider_id: String,
    /// `gitea`.
    pub provider_type: String,
    /// The account, as an application names it in `gitea_id`.
    pub gitea_id: String,
    /// Where the Gitea instance is.
    pub gitea_url: String,
    /// Whether the account is reached through another URL from the panel's
    /// own network.
    pub gitea_internal_url: Option<String>,
    /// The id of the OAuth application, when one is stored.
    pub client_id: Option<String>,
    /// Whether the secret of the OAuth application is stored.
    pub has_client_secret: bool,
    /// Whether an access token is stored.
    pub has_access_token: bool,
    /// Whether a refresh token is stored.
    pub has_refresh_token: bool,
    /// Whether the account can be used: an access token is stored.
    pub configured: bool,
}

/// The Bitbucket account of a git provider (GIT-022). No secret is in it.
#[derive(Debug, Serialize)]
pub struct BitbucketAccount {
    /// The git provider.
    pub provider_id: String,
    /// `bitbucket`.
    pub provider_type: String,
    /// The account, as an application names it in `bitbucket_id`.
    pub bitbucket_id: String,
    /// The Bitbucket username an app password is for.
    pub bitbucket_username: Option<String>,
    /// The workspace whose repositories are listed.
    pub bitbucket_workspace_name: Option<String>,
    /// Whether an API token is stored.
    pub has_api_token: bool,
    /// Whether an app password is stored.
    pub has_app_password: bool,
    /// Whether the account can be used: an API token is stored, or a
    /// username with an app password.
    pub configured: bool,
}

/// Whether something is stored in a column.
fn stored(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|value| !value.is_empty())
}

/// The account of a provider, in the table of its host.
enum Account {
    Github(github::Model),
    Gitlab(gitlab::Model),
    Gitea(gitea::Model),
    Bitbucket(bitbucket::Model),
    Azure(azure_devops::Model),
}

impl Account {
    /// The account of the provider `provider_id`, where it has one.
    async fn find(
        db: &(impl sea_orm::ConnectionTrait + Send),
        host: Host,
        provider_id: &str,
    ) -> Result<Option<Self>, ApiError> {
        Ok(match host {
            Host::Github => github::Entity::find()
                .filter(github::Column::GitProviderId.eq(provider_id))
                .one(db)
                .await
                .map_err(|e| host.not_read(e))?
                .map(Self::Github),
            Host::Gitlab => gitlab::Entity::find()
                .filter(gitlab::Column::GitProviderId.eq(provider_id))
                .one(db)
                .await
                .map_err(|e| host.not_read(e))?
                .map(Self::Gitlab),
            Host::Gitea => gitea::Entity::find()
                .filter(gitea::Column::GitProviderId.eq(provider_id))
                .one(db)
                .await
                .map_err(|e| host.not_read(e))?
                .map(Self::Gitea),
            Host::Bitbucket => bitbucket::Entity::find()
                .filter(bitbucket::Column::GitProviderId.eq(provider_id))
                .one(db)
                .await
                .map_err(|e| host.not_read(e))?
                .map(Self::Bitbucket),
            Host::Azure => azure_devops::Entity::find()
                .filter(azure_devops::Column::GitProviderId.eq(provider_id))
                .one(db)
                .await
                .map_err(|e| host.not_read(e))?
                .map(Self::Azure),
        })
    }

    /// The account as a route answers it, with its secrets masked.
    fn masked(self, provider_id: &str) -> AccountResponse {
        let provider_id = provider_id.to_owned();
        match self {
            Self::Github(account) => {
                let configured = account.github_app_id.is_some()
                    && stored(&account.github_private_key)
                    && account.github_installation_id.is_some();
                AccountResponse::Github(GithubAccount {
                    provider_id,
                    provider_type: "github".to_owned(),
                    github_id: account.github_id,
                    github_app_name: account.github_app_name,
                    github_app_id: account.github_app_id.map(i64::from),
                    github_installation_id: account.github_installation_id,
                    github_url: account.github_url,
                    has_private_key: stored(&account.github_private_key),
                    has_webhook_secret: stored(&account.github_webhook_secret),
                    configured,
                })
            }
            Self::Gitlab(account) => AccountResponse::Gitlab(GitlabAccount {
                provider_id,
                provider_type: "gitlab".to_owned(),
                gitlab_id: account.gitlab_id,
                gitlab_url: account.gitlab_url,
                gitlab_internal_url: account.gitlab_internal_url,
                application_id: account.application_id,
                has_secret: stored(&account.secret),
                has_access_token: stored(&account.access_token),
                has_refresh_token: stored(&account.refresh_token),
                configured: stored(&account.access_token),
            }),
            Self::Gitea(account) => AccountResponse::Gitea(GiteaAccount {
                provider_id,
                provider_type: "gitea".to_owned(),
                gitea_id: account.gitea_id,
                gitea_url: account.gitea_url,
                gitea_internal_url: account.gitea_internal_url,
                client_id: account.client_id,
                has_client_secret: stored(&account.client_secret),
                has_access_token: stored(&account.access_token),
                has_refresh_token: stored(&account.refresh_token),
                configured: stored(&account.access_token),
            }),
            Self::Azure(account) => {
                let has_token = stored(&account.token);
                AccountResponse::Azure(AzureAccount {
                    provider_id,
                    provider_type: "azure".to_owned(),
                    azure_devops_id: account.azure_devops_id,
                    organization_url: account.organization_url,
                    has_token,
                    has_webhook_secret: stored(&account.webhook_secret),
                    configured: has_token,
                })
            }
            Self::Bitbucket(account) => {
                let has_api_token = stored(&account.api_token);
                let has_app_password = stored(&account.app_password);
                let has_username = stored(&account.bitbucket_username);
                AccountResponse::Bitbucket(BitbucketAccount {
                    provider_id,
                    provider_type: "bitbucket".to_owned(),
                    bitbucket_id: account.bitbucket_id,
                    bitbucket_username: account.bitbucket_username,
                    bitbucket_workspace_name: account.bitbucket_workspace_name,
                    has_api_token,
                    has_app_password,
                    configured: has_api_token || (has_app_password && has_username),
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// The git provider of the account routes: one of the caller's organization
/// (`404` for any other, as for one that does not exist) and of the kind the
/// host's account goes with.
async fn provider_of(
    state: &AppState,
    auth: &AuthUser,
    host: Host,
    id: &str,
) -> Result<GitProviderModel, ApiError> {
    let provider = git_provider::load_provider(&state.db, auth, id).await?;
    if provider.provider_type != host.provider_type() {
        return Err(host.wrong_kind());
    }
    Ok(provider)
}

/// Refuse to change the kind of a git provider while it holds an account
/// (GIT-031): `409` naming, for each host the provider holds one with, the
/// route that takes it away. `kind` is the kind a request asks for; `None`
/// and the kind the provider has change nothing.
///
/// `db` is the transaction that holds the row of the provider, which
/// [`create`] holds while it stores an account: the accounts are read under
/// that lock, so none is stored between the reading and the change of the
/// kind. The account routes answer for the kind of the provider alone, so
/// once its kind has changed the account of the old host can be neither read,
/// changed nor taken away through them.
pub(crate) async fn refuse_new_kind(
    db: &(impl sea_orm::ConnectionTrait + Send),
    provider: &GitProviderModel,
    kind: Option<GitProviderType>,
) -> Result<(), ApiError> {
    let Some(kind) = kind else {
        return Ok(());
    };
    if kind == provider.provider_type {
        return Ok(());
    }
    let id = &provider.git_provider_id;
    let mut accounts = Vec::new();
    let mut routes = Vec::new();
    for host in [Host::Github, Host::Gitlab, Host::Gitea, Host::Bitbucket, Host::Azure] {
        if Account::find(db, host, id).await?.is_some() {
            accounts.push(format!("a {} account", host.label()));
            routes.push(format!("DELETE /{}/{id}/account?confirm=true", host.name()));
        }
    }
    let from = format!("{:?}", provider.provider_type).to_lowercase();
    let to = format!("{kind:?}").to_lowercase();
    let accounts = match accounts.as_slice() {
        [one] => one.to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => return Ok(()),
    };
    Err(ApiError::Conflict(format!(
        "this provider holds {accounts}, so its kind cannot change from {from} to {to}: take {} \
         away first with {}, then ask again",
        if routes.len() == 1 { "the account" } else { "them" },
        routes.join(" and ")
    )))
}

/// Whether the caller may write the account of a provider: only the member
/// who made it, or an admin, who runs the organization.
fn require_writer(auth: &AuthUser, provider: &GitProviderModel) -> Result<(), ApiError> {
    if auth.is_admin() || provider.user_id == auth.user_id() {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "only the member who made a git provider or an admin can write its account".to_owned(),
        ))
    }
}

/// The host a `/{host}/{id}/account` request came through, read from the
/// segment before the provider id in the path the caller sent.
///
/// The routes are registered per host (`/github/{id}/account` and the
/// like), so the path holds one capture, the id; the host is the segment
/// before it however the router is mounted.
fn host_of(uri: &axum::http::Uri, id: &str) -> String {
    let segments: Vec<&str> = uri.path().split('/').filter(|segment| !segment.is_empty()).collect();
    segments
        .iter()
        .rposition(|segment| *segment == id)
        .and_then(|at| at.checked_sub(1))
        .and_then(|at| segments.get(at))
        .map_or_else(String::new, |host| (*host).to_owned())
}

/// The host of the route and the provider it names.
fn route(host: &str, id: String) -> Result<(Host, String), ApiError> {
    let host = Host::parse(host)
        .ok_or_else(|| ApiError::NotFound(format!("no account route for {host}")))?;
    Ok((host, id))
}

/// The body of an account request, read for its host. The error names the
/// field that was wrong.
fn read_body<T: DeserializeOwned>(host: Host, body: serde_json::Value) -> Result<T, ApiError> {
    serde_json::from_value(body).map_err(|error| {
        ApiError::BadRequest(format!(
            "the body is not a valid {} account request: {error}",
            host.label()
        ))
    })
}

/// Make the account of a git provider (GIT-022).
///
/// `POST /{host}/{id}/account`, where `{id}` is the git provider and `{host}`
/// is `github`, `gitlab`, `gitea` or `bitbucket`. The provider must be of that
/// host's kind (`400`) and have no account yet (`409`), and only the member
/// who made it or an admin may ask (`403`). Every secret given is stored
/// encrypted, and with no `OXPLOY_DATA_KEY` nothing is stored (`503`). The
/// answer is the account with its secrets masked.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/github/{id}/account",
    operation_id = "git_provider_account_create",
    tag = "git_provider_account",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = CREATED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create(
    auth: AuthUser,
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Result<(StatusCode, Json<AccountResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    let (host, id) = route(&host_of(&uri, &id), id)?;
    let provider = provider_of(&state, &auth, host, &id).await?;
    require_writer(&auth, &provider)?;
    // One transaction, and the provider's row is locked first: the tables
    // do not keep a provider to one account, so two requests that make the
    // account at once are held apart here, and only one gets to insert.
    use sea_orm::{QuerySelect, TransactionTrait};
    let tx = state.db.begin().await?;
    let held = oxploy_infra::db::entities::git_provider::Entity::find_by_id(id.clone())
        .lock_exclusive()
        .one(&tx)
        .await?;
    let Some(held) = held else {
        return Err(ApiError::NotFound(format!("git provider {id} not found")));
    };
    // The kind was read before the lock was taken, and it changes while the
    // request waits for it (`refuse_new_kind` lets a change through where the
    // provider holds no account), so it is read again under the lock: the
    // account would be stored under a provider of another kind.
    if held.provider_type != host.provider_type() {
        return Err(host.wrong_kind());
    }
    if Account::find(&tx, host, &id).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "this provider already has a {} account: change it with PATCH, or delete it first",
            host.label()
        )));
    }
    let account = match host {
        Host::Gitlab => {
            let req: GitlabAccountRequest = read_body(host, body)?;
            let mut active = gitlab::ActiveModel {
                gitlab_id: Set(GitlabId::new().to_string()),
                git_provider_id: Set(id.clone()),
                gitlab_internal_url: Set(None),
                application_id: Set(None),
                secret: Set(None),
                ..Default::default()
            };
            write_gitlab(&mut active, None, req, &state)?;
            Account::Gitlab(active.insert(&tx).await?)
        }
        Host::Gitea => {
            let req: GiteaAccountRequest = read_body(host, body)?;
            let mut active = gitea::ActiveModel {
                gitea_id: Set(GiteaId::new().to_string()),
                git_provider_id: Set(id.clone()),
                gitea_internal_url: Set(None),
                client_id: Set(None),
                client_secret: Set(None),
                ..Default::default()
            };
            write_gitea(&mut active, None, req, &state)?;
            Account::Gitea(active.insert(&tx).await?)
        }
        Host::Bitbucket => {
            let req: BitbucketAccountRequest = read_body(host, body)?;
            let mut active = bitbucket::ActiveModel {
                bitbucket_id: Set(BitbucketId::new().to_string()),
                git_provider_id: Set(id.clone()),
                bitbucket_username: Set(None),
                app_password: Set(None),
                api_token: Set(None),
                bitbucket_workspace_name: Set(None),
                ..Default::default()
            };
            write_bitbucket(&mut active, None, req, &state)?;
            Account::Bitbucket(active.insert(&tx).await?)
        }
        Host::Azure => {
            let req: AzureAccountRequest = read_body(host, body)?;
            let mut active = azure_devops::ActiveModel {
                azure_devops_id: Set(AzureDevopsId::new().to_string()),
                git_provider_id: Set(id.clone()),
                token: Set(None),
                webhook_secret: Set(None),
                ..Default::default()
            };
            write_azure(&mut active, None, req, &state)?;
            Account::Azure(active.insert(&tx).await?)
        }
        Host::Github => {
            let req: GithubAccountRequest = read_body(host, body)?;
            let mut active = github::ActiveModel {
                github_id: Set(GithubId::new().to_string()),
                git_provider_id: Set(id.clone()),
                github_url: Set(String::new()),
                ..Default::default()
            };
            write_github(&mut active, None, req, &state)?;
            Account::Github(active.insert(&tx).await?)
        }
    };
    tx.commit().await?;
    tracing::info!(host = host.name(), "the account of a git provider was made");
    Ok((StatusCode::CREATED, Json(account.masked(&id))))
}

/// The account of a git provider, with its secrets masked (GIT-022).
///
/// `GET /{host}/{id}/account`. The caller may ask only for a provider they
/// may use, as for its branches: one they made, one shared with their
/// organization, or for an admin any of the organization's. The maker gets
/// the answer everyone else gets: whether each secret is stored, never the
/// secret.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/{id}/account",
    operation_id = "git_provider_account_read",
    tag = "git_provider_account",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read(
    auth: AuthUser,
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(id): Path<String>,
) -> Result<Json<AccountResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let (host, id) = route(&host_of(&uri, &id), id)?;
    let provider = git_provider::provider_for_use(&state.db, &auth, &id).await?;
    if provider.provider_type != host.provider_type() {
        return Err(host.wrong_kind());
    }
    let account = Account::find(&state.db, host, &id).await?.ok_or_else(|| host.no_account())?;
    Ok(Json(account.masked(&id)))
}

async fn account_written<T>(
    host: Host,
    write: impl Future<Output = Result<T, sea_orm::DbErr>>,
) -> Result<T, ApiError> {
    match write.await {
        Err(sea_orm::DbErr::RecordNotUpdated | sea_orm::DbErr::RecordNotFound(_)) => {
            Err(host.no_account())
        }
        written => written.map_err(ApiError::from),
    }
}

/// Change the account of a git provider (GIT-022).
///
/// `PATCH /{host}/{id}/account`. Every field is optional: one left out keeps
/// its stored value, `null` takes a value away, and a field a new account
/// cannot be made without cannot be taken away (`422`). Who may ask is as for
/// making the account, and a secret given is stored encrypted as there. The
/// answer is the account with its secrets masked. Read and written under the
/// lock of the provider's row; one gone meanwhile answers `404` (GIT-036). A
/// request is judged against what the account holds as it was read under that
/// lock, not against a value sea-orm leaves in the active model (GIT-037).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/github/{id}/account",
    operation_id = "git_provider_account_update",
    tag = "git_provider_account",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update(
    auth: AuthUser,
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<AccountResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    let (host, id) = route(&host_of(&uri, &id), id)?;
    let provider = provider_of(&state, &auth, host, &id).await?;
    require_writer(&auth, &provider)?;
    use sea_orm::{QuerySelect, TransactionTrait};
    let tx = state.db.begin().await?;
    let held = oxploy_infra::db::entities::git_provider::Entity::find_by_id(id.clone())
        .lock_exclusive()
        .one(&tx)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))?;
    if held.provider_type != host.provider_type() {
        return Err(host.wrong_kind());
    }
    let account = Account::find(&tx, host, &id).await?.ok_or_else(|| host.no_account())?;
    // The values a request is judged against are read from the account as it
    // was read under the lock, which the write is handed beside the active
    // model made of it (GIT-037).
    let account = match (host, account) {
        (Host::Gitlab, Account::Gitlab(account)) => {
            let req: GitlabAccountRequest = read_body(host, body)?;
            let mut active: gitlab::ActiveModel = account.clone().into();
            write_gitlab(&mut active, Some(&account), req, &state)?;
            Account::Gitlab(account_written(host, active.update(&tx)).await?)
        }
        (Host::Gitea, Account::Gitea(account)) => {
            let req: GiteaAccountRequest = read_body(host, body)?;
            let mut active: gitea::ActiveModel = account.clone().into();
            write_gitea(&mut active, Some(&account), req, &state)?;
            Account::Gitea(account_written(host, active.update(&tx)).await?)
        }
        (Host::Bitbucket, Account::Bitbucket(account)) => {
            let req: BitbucketAccountRequest = read_body(host, body)?;
            let mut active: bitbucket::ActiveModel = account.clone().into();
            write_bitbucket(&mut active, Some(&account), req, &state)?;
            Account::Bitbucket(account_written(host, active.update(&tx)).await?)
        }
        (Host::Azure, Account::Azure(account)) => {
            let req: AzureAccountRequest = read_body(host, body)?;
            let mut active: azure_devops::ActiveModel = account.clone().into();
            write_azure(&mut active, Some(&account), req, &state)?;
            Account::Azure(account_written(host, active.update(&tx)).await?)
        }
        (Host::Github, Account::Github(account)) => {
            let req: GithubAccountRequest = read_body(host, body)?;
            let mut active: github::ActiveModel = account.clone().into();
            write_github(&mut active, Some(&account), req, &state)?;
            Account::Github(account_written(host, active.update(&tx)).await?)
        }
        (host, _) => return Err(host.no_account()),
    };
    tx.commit().await?;
    tracing::info!(host = host.name(), "the account of a git provider was changed");
    Ok(Json(account.masked(&id)))
}

/// Take the account of a git provider away (GIT-022).
///
/// `DELETE /{host}/{id}/account?confirm=true`. Who may ask is as for making
/// the account. The provider stays, without an account, and the applications
/// and composes that name the account keep naming it: they clone without its
/// credentials from then on. As the rule on destructive actions asks, the
/// request says `confirm=true`, and without it nothing is taken away (`400`).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/github/{id}/account",
    operation_id = "git_provider_account_delete",
    tag = "git_provider_account",
    params(("id" = String, Path), DeleteAccountQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete(
    auth: AuthUser,
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Path(id): Path<String>,
    Query(query): Query<DeleteAccountQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::GitProvider)?;
    let (host, id) = route(&host_of(&uri, &id), id)?;
    if query.confirm != Some(true) {
        return Err(ApiError::BadRequest(
            "send confirm=true to say you mean it: the applications and composes that name this \
             account clone without its credentials once it is gone"
                .to_owned(),
        ));
    }
    let provider = provider_of(&state, &auth, host, &id).await?;
    require_writer(&auth, &provider)?;
    let Some(account) = Account::find(&state.db, host, &id).await? else {
        return Err(host.no_account());
    };
    let _deleted = match account {
        Account::Github(account) => {
            github::Entity::delete_by_id(account.github_id).exec(&state.db).await?
        }
        Account::Gitlab(account) => {
            gitlab::Entity::delete_by_id(account.gitlab_id).exec(&state.db).await?
        }
        Account::Gitea(account) => {
            gitea::Entity::delete_by_id(account.gitea_id).exec(&state.db).await?
        }
        Account::Azure(account) => {
            azure_devops::Entity::delete_by_id(account.azure_devops_id).exec(&state.db).await?
        }
        Account::Bitbucket(account) => {
            bitbucket::Entity::delete_by_id(account.bitbucket_id).exec(&state.db).await?
        }
    };
    tracing::info!(host = host.name(), "the account of a git provider was taken away");
    Ok(Json(serde_json::json!({
        "ok": true,
        "provider_id": id,
        "provider_type": host.name(),
    })))
}

// ---------------------------------------------------------------------------
// Reading a Bitbucket account back
// ---------------------------------------------------------------------------

/// The credentials of a Bitbucket account, read back.
#[derive(Debug, Default)]
pub(crate) struct BitbucketCredentials {
    /// The Bitbucket username an app password is for.
    pub username: Option<String>,
    /// The app password, where one is stored.
    pub app_password: Option<String>,
    /// The API token, where one is stored.
    pub api_token: Option<String>,
}

impl BitbucketCredentials {
    /// The client of the account: with its API token, or else with its
    /// username and app password. `None` when it stores neither whole.
    #[must_use]
    pub fn client(&self) -> Option<BitbucketClient> {
        if let Some(token) = &self.api_token {
            return Some(BitbucketClient::with_api_token(token));
        }
        Some(BitbucketClient::new(
            self.username.as_deref().filter(|name| !name.is_empty())?,
            self.app_password.as_deref()?,
        ))
    }
}

/// Read the credentials of a Bitbucket account back under the data key: the
/// account routes store its API token and app password encrypted (P10.S06),
/// and an account stored before them holds them in the clear, which reads
/// back as it is.
///
/// # Errors
///
/// [`ApiError::Upstream`] when a stored credential cannot be read back. The
/// message holds no credential.
pub(crate) fn bitbucket_credentials(
    key: Option<&Vec<u8>>,
    account: &bitbucket::Model,
) -> Result<BitbucketCredentials, ApiError> {
    let read = |field: &str, stored: &str| {
        crypto::decrypt_value(key, stored).map_err(|error| {
            tracing::warn!(
                bitbucket_id = %account.bitbucket_id,
                "the {field} of a Bitbucket account cannot be read back"
            );
            ApiError::Upstream(format!(
                "the {field} of the Bitbucket account cannot be read: {error}"
            ))
        })
    };
    let plain = |field: &str, value: &Option<String>| {
        value
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| read(field, value))
            .transpose()
    };
    Ok(BitbucketCredentials {
        username: account.bitbucket_username.clone(),
        app_password: plain("app password", &account.app_password)?,
        api_token: plain("API token", &account.api_token)?,
    })
}
