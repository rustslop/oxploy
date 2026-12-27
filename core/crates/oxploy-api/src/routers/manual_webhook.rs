//! Manual webhook secrets (P10.S04, GIT-014 and GIT-021; P10.S10, GIT-026).
//!
//! An application that names no connected account (a public repository read
//! by its URL, or a `git` source) has no App or OAuth account whose webhook
//! secret could vouch for a push. It keeps a secret of its own for each host,
//! and a push webhook signed with it deploys that application alone. A GitHub
//! `pull_request` webhook signed with the manual GitHub secret gets the same
//! application the preview a webhook of an App installation gets, asking no
//! GitHub account. The secret is stored encrypted under `OXPLOY_DATA_KEY` and
//! is never answered back: the route that sets one returns a generated secret
//! once.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::application::ActiveModel;
use oxploy_infra::db::entities::application::Model as ApplicationModel;
use oxploy_infra::db::entities::enums::SourceType;
use oxploy_providers::webhook::{self, SignatureHash};
use serde::Deserialize;
use tracing::{instrument, warn};

/// The hosts whose push a manual secret can vouch for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManualWebhookHost {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Gitea.
    Gitea,
    /// Bitbucket.
    Bitbucket,
    /// Azure DevOps.
    Azure,
    /// Soft Serve.
    SoftServe,
}

/// Every host, in the order the routes list them.
const HOSTS: [ManualWebhookHost; 6] = [
    ManualWebhookHost::Github,
    ManualWebhookHost::Gitlab,
    ManualWebhookHost::Gitea,
    ManualWebhookHost::Bitbucket,
    ManualWebhookHost::Azure,
    ManualWebhookHost::SoftServe,
];

impl ManualWebhookHost {
    /// The host as a route and an answer write it.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        HOSTS.into_iter().find(|host| host.name() == name)
    }

    /// The host as a route and an answer write it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Gitea => "gitea",
            Self::Bitbucket => "bitbucket",
            Self::Azure => "azure",
            Self::SoftServe => "soft-serve",
        }
    }

    /// The host as a deployment title names it.
    fn label(self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitlab => "GitLab",
            Self::Gitea => "Gitea",
            Self::Bitbucket => "Bitbucket",
            Self::Azure => "Azure DevOps",
            Self::SoftServe => "Soft Serve",
        }
    }

    /// The path a webhook of this host is sent to, from the root of the API.
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Github => "/api/v1/github/webhook",
            Self::Gitlab => "/api/v1/gitlab/webhook",
            Self::Gitea => "/api/v1/gitea/webhook",
            Self::Bitbucket => "/api/v1/bitbucket/webhook",
            Self::Azure => "/api/v1/azure/webhook",
            Self::SoftServe => "/api/v1/soft-serve/webhook",
        }
    }

    /// The source of an application that reads its repository through this
    /// host's own columns. Soft Serve has none: its repositories are read by
    /// URL.
    pub(crate) fn source_type(self) -> Option<SourceType> {
        match self {
            Self::Github => Some(SourceType::Github),
            Self::Gitlab => Some(SourceType::Gitlab),
            Self::Gitea => Some(SourceType::Gitea),
            Self::Bitbucket => Some(SourceType::Bitbucket),
            Self::Azure => Some(SourceType::Azure),
            Self::SoftServe => None,
        }
    }

    /// Whether the application names an account of this host.
    fn names_account(self, app: &ApplicationModel) -> bool {
        let set = |id: Option<&String>| id.is_some_and(|id| !id.is_empty());
        match self {
            Self::Github => set(app.github_id.as_ref()),
            Self::Gitlab => set(app.gitlab_id.as_ref()),
            Self::Gitea => set(app.gitea_id.as_ref()),
            Self::Bitbucket => set(app.bitbucket_id.as_ref()),
            Self::Azure => set(app.azure_devops_id.as_ref()),
            Self::SoftServe => false,
        }
    }
}

/// The repository and the branch a push names, and the host it came from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Push<'a> {
    /// The owner, the namespace or the workspace. A Soft Serve push names its
    /// repository by name alone.
    pub owner: Option<&'a str>,
    /// The repository.
    pub repository: &'a str,
    /// The branch pushed to.
    pub branch: &'a str,
    /// The host the push came from (GIT-052,
    /// [`super::git_provider::push_host`]), which a `git` source has to name
    /// for the push to deploy it, and which the account of a `github`,
    /// `gitlab`, `gitea` or `bitbucket` source has to be on (GIT-061). `None`
    /// where none is known: a Soft Serve push names none, and its repository is
    /// matched by the path alone (GIT-021).
    pub instance: Option<&'a str>,
}

/// What came of offering a webhook to the applications whose manual secret
/// could have signed it.
pub(crate) enum Delivered {
    /// No application with a manual secret for this host is named by the
    /// webhook. The receiver goes on as it did before manual secrets existed.
    Unsigned,
    /// What the receiver answers: `401` where the webhook names applications
    /// with a secret and is signed with none of theirs, else what became of
    /// the deploys or the previews of the applications whose secret signed it.
    Answer(Result<Json<serde_json::Value>, ApiError>),
}

/// Whether a push is a push to the repository and branch of `app`, as an
/// application that names no account of the host reads them, and came from the
/// host its clone goes to (GIT-052).
///
/// A `git` source names its repository and its branch as its clone reads them,
/// as the receivers of the four hosts read them too
/// ([`super::git_provider::git_source_of_push`], GIT-044, GIT-051): the URL its
/// `custom_git_url` holds where that is not empty and else the one its shared
/// `repository` holds where it is one of its own, by the host the push came
/// from as well as by its path, and the branch its `custom_git_branch` holds
/// where that is not empty and else its shared `branch`.
///
/// An application of the host's own source is named by the owner, the
/// repository and the branch its clone reads
/// ([`super::git_provider::application_of_push`], GIT-040): the columns of its
/// host where they hold something, and else `owner`, `repository` and `branch`.
/// It takes a manual secret only while it names no account: with one, the
/// account's own webhook secret speaks for it. And the push has to come from
/// the host its clone goes to (GIT-061): with no account named, that is
/// github.com, gitlab.com or bitbucket.org, and no host at all for a `gitea`
/// source, which no push deploys here for its clone goes to none there is.
fn names(app: &ApplicationModel, host: ManualWebhookHost, push: &Push<'_>) -> bool {
    if push.branch.is_empty() || push.repository.is_empty() {
        return false;
    }
    if app.source_type == SourceType::Git {
        return super::git_provider::git_source_of_push(app, push);
    }
    host.source_type() == Some(app.source_type)
        && !host.names_account(app)
        && super::git_provider::application_of_push(
            app,
            host,
            push,
            &super::github::SourceHosts::default(),
        )
}

pub(crate) fn basic_password(header: &str) -> Option<String> {
    let (scheme, encoded) = header.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded.trim()).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    decoded.split_once(':').map(|(_, password)| password.to_owned())
}

/// Whether the delivery is signed with `secret` as `host` signs its
/// deliveries.
fn signed_by(host: ManualWebhookHost, headers: &HeaderMap, secret: &str, body: &[u8]) -> bool {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    match host {
        ManualWebhookHost::Github => header("x-hub-signature-256").is_some_and(|s| {
            webhook::hmac_signature_matches(s, secret, body, SignatureHash::Sha256)
        }),
        ManualWebhookHost::Gitlab => {
            header("x-gitlab-token").is_some_and(|token| webhook::secret_matches(token, secret))
        }
        ManualWebhookHost::Gitea => {
            header("x-gitea-signature").or_else(|| header("x-gogs-signature")).is_some_and(|s| {
                webhook::hmac_signature_matches(s, secret, body, SignatureHash::Sha256)
            })
        }
        ManualWebhookHost::Bitbucket => header("x-hub-signature").is_some_and(|signature| {
            signature.trim().split_once('=').is_some_and(|(method, digest)| {
                SignatureHash::from_method(method)
                    .is_some_and(|hash| webhook::hmac_signature_matches(digest, secret, body, hash))
            })
        }),
        ManualWebhookHost::Azure => header("authorization")
            .and_then(basic_password)
            .is_some_and(|password| webhook::secret_matches(&password, secret)),
        ManualWebhookHost::SoftServe => header("x-softserve-signature").is_some_and(|s| {
            webhook::hmac_signature_matches(s, secret, body, SignatureHash::Sha256)
        }),
    }
}

/// The applications that `names` picks out and whose manual secret for `host`
/// signed the delivery.
///
/// `None` where no application it names keeps one ([`Delivered::Unsigned`]),
/// and [`ApiError::Unauthorized`] where those that keep one signed it with
/// none of theirs. A secret that cannot be read is left out with a warning.
async fn signed_applications(
    state: &AppState,
    host: ManualWebhookHost,
    headers: &HeaderMap,
    body: &[u8],
    names: impl Fn(&ApplicationModel) -> bool,
) -> Result<Option<Vec<ApplicationModel>>, ApiError> {
    let key = state.encryption_key.as_deref();
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let mut keepers = Vec::new();
    for app in apps {
        if !names(&app) {
            continue;
        }
        let Some(stored) = stored_secret(&app, host) else {
            continue;
        };
        match crate::crypto::decrypt_value(key, stored) {
            Ok(secret) => keepers.push((app, secret)),
            Err(error) => warn!(
                application_id = %app.application_id,
                host = host.name(),
                error = %error,
                "the manual webhook secret of an application cannot be read; it is left out"
            ),
        }
    }
    if keepers.is_empty() {
        return Ok(None);
    }
    let signed = keepers
        .into_iter()
        .filter(|(_, secret)| signed_by(host, headers, secret, body))
        .map(|(app, _)| app)
        .collect::<Vec<_>>();
    if signed.is_empty() {
        warn!(
            host = host.name(),
            "a webhook names applications with a manual secret and is signed with none of theirs"
        );
        return Err(ApiError::Unauthorized);
    }
    Ok(Some(signed))
}

pub(crate) fn ignore_watch_paths(applications: &mut [ApplicationModel]) {
    for application in applications {
        application.watch_paths = None;
    }
}

/// Carry out a push webhook through the manual secrets of the applications
/// it names (GIT-014).
///
/// The applications are those that name no account of `host`, whose
/// repository and branch are the push's, and that keep a secret for `host`.
/// Where there is none the push is [`Delivered::Unsigned`]. Where there are,
/// the push is authenticated by their secrets alone, whatever
/// `OXPLOY_WEBHOOK_ALLOW_UNSIGNED` says: it deploys the applications whose
/// secret signed it, and answers `401` when none did.
///
/// A commit message with a skip keyword deploys nothing, and the watch paths
/// of each application gate its own deploy, as for any other push.
pub(crate) async fn deliver(
    state: &AppState,
    host: ManualWebhookHost,
    headers: &HeaderMap,
    body: &[u8],
    push: Push<'_>,
    commit_message: &str,
    changed_files: Option<&[String]>,
) -> Result<Delivered, ApiError> {
    let Some(mut applications) =
        signed_applications(state, host, headers, body, |app| names(app, host, &push)).await?
    else {
        return Ok(Delivered::Unsigned);
    };
    if webhook::has_skip_keyword(commit_message) {
        return Ok(Delivered::Answer(Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
            "authenticated_by": "manual_secret",
        })))));
    }

    if changed_files.is_none() {
        ignore_watch_paths(&mut applications);
    }
    let triggered = super::git_provider::spawn_deploys_for_apps(
        state,
        host.label(),
        applications,
        changed_files.unwrap_or_default(),
    )
    .await?;
    let count = triggered.len();
    Ok(Delivered::Answer(Ok(Json(serde_json::json!({
        "status": if count == 0 { "ignored" } else { "triggered" },
        "triggered_applications": triggered,
        "count": count,
        "authenticated_by": "manual_secret",
        "message": if count == 0 {
            "No changed file matches the watch paths of the applications the manual secret signed for"
        } else {
            "Deployed by a manual webhook secret"
        },
    })))))
}

/// The secrets an account push may be signed with (GIT-076): the OAuth
/// application secret of the account (the stable value a GitLab or Gitea
/// webhook's secret token / signing secret can be set to), and the
/// account's access token, read through the token lifecycle so an
/// expired one is refreshed first. A secret that cannot be read is left
/// out with a warning, as a manual secret is.
async fn account_secrets(
    state: &AppState,
    host: ManualWebhookHost,
    account_id: &str,
) -> Vec<String> {
    use sea_orm::EntityTrait;
    let key = state.encryption_key.as_deref();
    let mut secrets = Vec::new();
    let oauth_secret = match host {
        ManualWebhookHost::Gitlab => {
            match oxploy_infra::db::entities::gitlab::Entity::find_by_id(account_id.to_owned())
                .one(&state.db)
                .await
            {
                Ok(Some(row)) => row.secret,
                Ok(None) => None,
                Err(error) => {
                    warn!(account = account_id, error = %error, "a GitLab account could not be read for its webhook");
                    None
                }
            }
        }
        ManualWebhookHost::Gitea => {
            match oxploy_infra::db::entities::gitea::Entity::find_by_id(account_id.to_owned())
                .one(&state.db)
                .await
            {
                Ok(Some(row)) => row.client_secret,
                Ok(None) => None,
                Err(error) => {
                    warn!(account = account_id, error = %error, "a Gitea account could not be read for its webhook");
                    None
                }
            }
        }
        _ => None,
    };
    if let Some(stored) = oauth_secret.filter(|stored| !stored.is_empty()) {
        match crate::crypto::decrypt_value(key, &stored) {
            Ok(secret) => secrets.push(secret),
            Err(error) => warn!(
                account = account_id,
                host = host.name(),
                error = %error,
                "the OAuth secret of an account cannot be read; it verifies no webhook"
            ),
        }
    }
    let token_host = match host {
        ManualWebhookHost::Gitlab => Some(oxploy_jobs::git_token::TokenHost::Gitlab),
        ManualWebhookHost::Gitea => Some(oxploy_jobs::git_token::TokenHost::Gitea),
        _ => None,
    };
    if let Some(token_host) = token_host
        && let Ok(token) = super::git_provider::usable_token(
            &state.db,
            super::git_provider::data_key(state),
            token_host,
            account_id,
        )
        .await
        && !token.is_empty()
    {
        secrets.push(token);
    }
    secrets
}

/// Carry out a push webhook through the account an application names
/// (GIT-076).
///
/// The applications are those naming a GitLab or Gitea account whose
/// repository, branch and instance are the push's
/// ([`super::git_provider::application_of_push`]). The push is verified
/// against each such account's own secrets ([`account_secrets`]): a
/// GitLab `X-Gitlab-Token` equal to one of them, a Gitea HMAC-SHA256
/// signature under one of them. Where no such application is named the
/// delivery is [`Delivered::Unsigned`]; where they are named and none
/// verifies, [`ApiError::Unauthorized`]. A commit message with a skip
/// keyword deploys nothing, as for a manual secret.
pub(crate) async fn deliver_account(
    state: &AppState,
    host: ManualWebhookHost,
    headers: &HeaderMap,
    body: &[u8],
    push: Push<'_>,
    commit_message: &str,
    changed_files: &[String],
) -> Result<Delivered, ApiError> {
    if !matches!(host, ManualWebhookHost::Gitlab | ManualWebhookHost::Gitea) {
        return Ok(Delivered::Unsigned);
    }
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let hosts = super::github::SourceHosts::read(
        &state.db,
        apps.iter()
            .filter(|app| host.source_type() == Some(app.source_type))
            .map(super::github::RepositorySource::from),
    )
    .await?;
    let named: Vec<ApplicationModel> = apps
        .into_iter()
        .filter(|app| {
            host.source_type() == Some(app.source_type)
                && host.names_account(app)
                && super::git_provider::application_of_push(app, host, &push, &hosts)
        })
        .collect();
    if named.is_empty() {
        return Ok(Delivered::Unsigned);
    }

    let has_signature = match host {
        ManualWebhookHost::Gitlab => headers.contains_key("x-gitlab-token"),
        ManualWebhookHost::Gitea => {
            headers.contains_key("x-gitea-signature") || headers.contains_key("x-gogs-signature")
        }
        _ => false,
    };
    let mut verified = Vec::new();
    if has_signature {
        for app in named {
            let account_id = match host {
                ManualWebhookHost::Gitlab => app.gitlab_id.clone(),
                ManualWebhookHost::Gitea => app.gitea_id.clone(),
                _ => None,
            };
            let Some(account_id) = account_id.filter(|id| !id.is_empty()) else { continue };
            let secrets = account_secrets(state, host, &account_id).await;
            if secrets.iter().any(|secret| signed_by(host, headers, secret, body)) {
                verified.push(app);
            }
        }
    }
    if verified.is_empty() {
        warn!(
            host = host.name(),
            "a webhook names account applications and is signed with none of their secrets"
        );
        return Err(ApiError::Unauthorized);
    }
    if webhook::has_skip_keyword(commit_message) {
        return Ok(Delivered::Answer(Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
            "authenticated_by": "account_secret",
        })))));
    }

    let triggered =
        super::git_provider::spawn_deploys_for_apps(state, host.label(), verified, changed_files)
            .await?;
    let count = triggered.len();
    Ok(Delivered::Answer(Ok(Json(serde_json::json!({
        "status": if count == 0 { "ignored" } else { "triggered" },
        "triggered_applications": triggered,
        "count": count,
        "authenticated_by": "account_secret",
        "message": if count == 0 {
            "No changed file matches the watch paths of the applications the account signed for"
        } else {
            "Deployed by the account's webhook secret"
        },
    })))))
}

/// Whether a pull request is one of `app` as an application that names no
/// GitHub account reads its repository (GIT-026).
///
/// `app` is one of the applications of the pull request, of its repository
/// alone where it is closed, whatever the branch
/// ([`super::git_provider::application_of_repository`],
/// [`super::git_provider::application_of_pull_request`]); it is read through
/// GitHub or by the URL of a `git` source, the two a manual GitHub secret
/// speaks for; and it names no GitHub account, which a `git` source never
/// goes by.
///
/// And the pull request has to come from the host its clone goes to (GIT-065):
/// github.com, as an application that names no account is cloned from there
/// ([`super::github::SourceHosts::default()`], as `names` reads a push), so
/// that a pull request on another GitHub queues a preview of none of them.
fn names_pull_request(
    app: &ApplicationModel,
    pull_request: &super::github::PullRequestWebhook<'_>,
) -> bool {
    let through_github_or_url = matches!(app.source_type, SourceType::Git | SourceType::Github);
    let names_no_account =
        app.source_type == SourceType::Git || !ManualWebhookHost::Github.names_account(app);
    let of_it = if pull_request.closed() {
        super::git_provider::application_of_repository(
            app,
            pull_request.owner,
            pull_request.repository,
            pull_request.instance.as_deref(),
            &super::github::SourceHosts::default(),
        )
    } else {
        super::git_provider::application_of_pull_request(
            app,
            pull_request.owner,
            pull_request.repository,
            pull_request.base_branch,
            pull_request.instance.as_deref(),
            &super::github::SourceHosts::default(),
        )
    };
    through_github_or_url && names_no_account && of_it
}

/// Carry out a GitHub `pull_request` webhook through the manual secrets of
/// the applications it names (GIT-026): what a webhook of an App installation
/// gets them, minus what needs an account to ask.
///
/// The applications are those of the pull request that name no GitHub account,
/// are cloned from the host it came from ([`names_pull_request`], GIT-065) and
/// keep a manual secret for GitHub, and the webhook is authenticated by
/// their secrets alone, as a push is ([`deliver`]): `401` where those it names
/// signed it with none of theirs, and [`Delivered::Unsigned`] where none keeps
/// a secret. One opened or synchronized queues a preview of each application
/// whose secret signed it, through
/// [`super::git_provider::spawn_matching_previews`], with previews off or the
/// limit reached said under `skipped` as for an App; one closed takes the
/// previews those applications keep for the pull request down, and no other;
/// any other action is ignored.
///
/// No GitHub account is asked, since the applications name none: nothing is
/// left on the pull request, the comments an App would post being only
/// answered, and a pull request from a fork is judged without asking what its
/// author may do in the repository
/// ([`super::github::fork_preview_unasked`]).
pub(crate) async fn deliver_pull_request(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
    pull_request: &super::github::PullRequestWebhook<'_>,
) -> Result<Delivered, ApiError> {
    let host = ManualWebhookHost::Github;
    let Some(applications) = signed_applications(state, host, headers, body, |app| {
        names_pull_request(app, pull_request)
    })
    .await?
    else {
        return Ok(Delivered::Unsigned);
    };
    const BY: &str = "manual_secret";
    if pull_request.closed() {
        let outcome =
            super::preview_deployment::close_previews_of(state, &applications, pull_request.number)
                .await?;
        return Ok(Delivered::Answer(Ok(outcome.answered(Some(BY)))));
    }
    if !pull_request.opened_or_synchronized() {
        return Ok(Delivered::Answer(Ok(Json(serde_json::json!({
            "status": "ignored",
            "action": pull_request.action,
            "message": "Only opened/synchronize pull requests trigger preview deploys, and closed ones remove them",
            "authenticated_by": BY,
        })))));
    }
    let spawn = super::git_provider::spawn_matching_previews(
        state,
        host.label(),
        pull_request.owner,
        pull_request.repository,
        pull_request.base_branch,
        pull_request.instance.as_deref(),
        pull_request.number,
        pull_request.branch,
        pull_request.title,
        pull_request.url,
        pull_request.head_sha,
        pull_request.from_fork,
        pull_request.author,
        super::git_provider::Vouched::ManualSecret(&applications),
    )
    .await?;
    Ok(Delivered::Answer(Ok(spawn.answered(Some(BY)))))
}

/// `POST /soft-serve/webhook`: a push from a Soft Serve server (GIT-021).
///
/// Soft Serve sends `X-SoftServe-Event: push` with a body shaped like
/// GitHub's push, signed with the webhook's secret in
/// `X-SoftServe-Signature` where one is set. No account of Oxploy is ever
/// connected to a Soft Serve server, so the push deploys the applications
/// with a `git` source whose repository is the one pushed to and whose branch
/// is the one pushed to, through their manual Soft Serve secret
/// ([`deliver`]). A push that no secret signs is `401`, and deploys nothing.
///
/// The delivery is recorded with what this answered
/// ([`super::webhook_delivery`], GIT-019), a refused one as well.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/soft-serve/webhook",
    operation_id = "manual_webhook_soft_serve_webhook",
    tag = "manual_webhook",
    responses((status = OK, body = Object)),
)]
pub async fn soft_serve_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming =
        super::webhook_delivery::Incoming::read(ManualWebhookHost::SoftServe, &headers, &body);
    let answer = soft_serve_webhook_received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

/// Carry a Soft Serve webhook out, as [`soft_serve_webhook`] does without
/// recording.
async fn soft_serve_webhook_received(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
    let event = headers
        .get("x-softserve-event")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if event == "ping" {
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "Ping received, webhook is active",
        })));
    }
    if event != "push" {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": event,
            "message": "Only push events trigger deploys",
        })));
    }

    let payload: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("Invalid Soft Serve webhook: {e}")))?;
    let names = headers
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect::<std::collections::HashMap<String, String>>();
    let Some(parsed) = oxploy_providers::soft_serve::parse_soft_serve_headers(&names, &payload)
    else {
        return Err(ApiError::BadRequest("missing X-SoftServe-Event header".to_owned()));
    };
    tracing::info!(repository = ?parsed.repository, "received Soft Serve webhook");

    let (Some(branch), Some(repository)) = (parsed.branch.as_deref(), parsed.repository.as_deref())
    else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No branch or repository info in payload",
        })));
    };
    // A Soft Serve push lists the files of each commit as GitHub does.
    let changed_files = webhook::push_changed_files(webhook::GitProvider::Github, &payload);

    match deliver(
        state,
        ManualWebhookHost::SoftServe,
        headers,
        body,
        Push { owner: None, repository, branch, instance: None },
        &parsed.commit_message,
        Some(&changed_files),
    )
    .await?
    {
        Delivered::Answer(answer) => answer,
        Delivered::Unsigned => Err(ApiError::Unauthorized),
    }
}

// ---------------------------------------------------------------------------
// Managing the secrets
// ---------------------------------------------------------------------------

/// What `GET /applications/{id}/manual-webhook` says of one host.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ManualWebhookStatus {
    /// The host.
    pub provider: String,
    /// Where the host sends its push webhook, from the root of the API.
    pub url: String,
    /// Whether the application keeps a secret for the host.
    pub configured: bool,
}

/// What `GET /applications/{id}/manual-webhook` answers.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ManualWebhooksResponse {
    /// The application.
    pub application_id: String,
    /// One entry for each host.
    pub webhooks: Vec<ManualWebhookStatus>,
}

/// The answer of `PUT /applications/{id}/manual-webhook/{host}`.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ManualWebhookSetResponse {
    /// The application.
    pub application_id: String,
    /// The host.
    pub provider: String,
    /// Where the host sends its push webhook, from the root of the API.
    pub url: String,
    /// The secret, only when the request gave none and one was made: this is
    /// the only time it is answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

/// The body of `PUT /applications/{id}/manual-webhook/{host}`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetManualWebhookSecretRequest {
    /// The secret, 8 to 256 characters. With none, one is made and answered.
    pub secret: Option<String>,
}

/// The application of the route, as the caller may know it.
async fn application_of(state: &AppState, id: &str) -> Result<ApplicationModel, ApiError> {
    oxploy_infra::db::services::core::find_application_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))
}

/// The stored secret of `app` for `host`, where it keeps one.
fn stored_secret(app: &ApplicationModel, host: ManualWebhookHost) -> Option<&str> {
    let stored = match host {
        ManualWebhookHost::Github => app.manual_webhook_secret_github.as_deref(),
        ManualWebhookHost::Gitlab => app.manual_webhook_secret_gitlab.as_deref(),
        ManualWebhookHost::Gitea => app.manual_webhook_secret_gitea.as_deref(),
        ManualWebhookHost::Bitbucket => app.manual_webhook_secret_bitbucket.as_deref(),
        ManualWebhookHost::Azure => app.manual_webhook_secret_azure.as_deref(),
        ManualWebhookHost::SoftServe => app.manual_webhook_secret_soft_serve.as_deref(),
    };
    stored.filter(|stored| !stored.is_empty())
}

/// Write `stored` as the secret of `app` for `host`, or take it away with
/// `None`.
fn assign_secret(active: &mut ActiveModel, host: ManualWebhookHost, stored: Option<String>) {
    use sea_orm::Set;
    match host {
        ManualWebhookHost::Github => active.manual_webhook_secret_github = Set(stored),
        ManualWebhookHost::Gitlab => active.manual_webhook_secret_gitlab = Set(stored),
        ManualWebhookHost::Gitea => active.manual_webhook_secret_gitea = Set(stored),
        ManualWebhookHost::Bitbucket => active.manual_webhook_secret_bitbucket = Set(stored),
        ManualWebhookHost::Azure => active.manual_webhook_secret_azure = Set(stored),
        ManualWebhookHost::SoftServe => active.manual_webhook_secret_soft_serve = Set(stored),
    }
}

/// Whether `app` may keep a secret for `host`: it names no account of the
/// host. The error says which account speaks for its pushes instead.
fn requires_no_account(app: &ApplicationModel, host: ManualWebhookHost) -> Result<(), ApiError> {
    if app.source_type == SourceType::Git || !host.names_account(app) {
        return Ok(());
    }
    Err(ApiError::Conflict(format!(
        "the application names a connected {} account, whose own webhook secret speaks for its \
         pushes; a manual secret is for an application with no connected provider",
        host.name()
    )))
}

/// `GET /applications/{id}/manual-webhook`: where each host sends its push
/// webhook for the application, and whether the application keeps a secret
/// for it. No secret is answered.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/manual-webhook",
    operation_id = "manual_webhook_manual_webhooks",
    tag = "manual_webhook",
    params(("id" = String, Path)),
    responses((status = OK, body = ManualWebhooksResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn manual_webhooks(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ManualWebhooksResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = application_of(&state, &id).await?;
    let webhooks = HOSTS
        .into_iter()
        .map(|host| ManualWebhookStatus {
            provider: host.name().to_owned(),
            url: host.path().to_owned(),
            configured: stored_secret(&app, host).is_some(),
        })
        .collect();
    Ok(Json(ManualWebhooksResponse { application_id: app.application_id, webhooks }))
}

/// Set the manual webhook secret of an application for a host (GIT-014).
///
/// `PUT /applications/{id}/manual-webhook/{host}`, where `host` is `github`,
/// `gitlab`, `gitea`, `bitbucket`, `azure` or `soft-serve`. The body may give the
/// `secret`; with none, one is made and answered once. The secret is stored
/// encrypted, so without `OXPLOY_DATA_KEY` nothing is stored and the answer
/// is `503`. An application that names a connected account of the host gets
/// none: `409`.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/applications/{id}/manual-webhook/{host}",
    operation_id = "manual_webhook_set_manual_webhook_secret",
    tag = "manual_webhook",
    params(("id" = String, Path), ("host" = String, Path)),
    responses((status = OK, body = ManualWebhookSetResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_manual_webhook_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, host)): Path<(String, String)>,
    body: Option<Json<SetManualWebhookSecretRequest>>,
) -> Result<Json<ManualWebhookSetResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let host = ManualWebhookHost::parse(&host)
        .ok_or_else(|| ApiError::NotFound(format!("unknown webhook host {host}")))?;
    let app = application_of(&state, &id).await?;
    requires_no_account(&app, host)?;

    let given = body.and_then(|Json(body)| body.secret).map(|secret| secret.trim().to_owned());
    let (secret, made) = match given {
        Some(secret) => {
            if !(8..=256).contains(&secret.len()) || secret.chars().any(char::is_control) {
                return Err(ApiError::Validation {
                    fields: [(
                        "secret".to_owned(),
                        vec![
                            "the secret must be 8 to 256 characters, with no control character"
                                .to_owned(),
                        ],
                    )]
                    .into(),
                });
            }
            (secret, false)
        }
        None => (oxploy_auth::generate_key(), true),
    };

    let key = state.encryption_key.as_deref();
    if key.is_none() {
        return Err(ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid: a manual webhook secret is not stored \
             unencrypted. Set it to a 32-byte hex AES-256 key (see docs/configuration.md) and \
             restart the server."
                .to_owned(),
        ));
    }
    let stored = crate::crypto::encrypt_value(key, &secret).map_err(ApiError::from)?;

    let mut active: ActiveModel = app.into();
    assign_secret(&mut active, host, Some(stored));
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    tracing::info!(application_id = %id, host = host.name(), "manual webhook secret set");
    Ok(Json(ManualWebhookSetResponse {
        application_id: id,
        provider: host.name().to_owned(),
        url: host.path().to_owned(),
        secret: made.then_some(secret),
    }))
}

/// Take the manual webhook secret of an application for a host away
/// (GIT-014).
///
/// `DELETE /applications/{id}/manual-webhook/{host}`. A push for that host
/// deploys the application from then on only as it did before it had one.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/applications/{id}/manual-webhook/{host}",
    operation_id = "manual_webhook_delete_manual_webhook_secret",
    tag = "manual_webhook",
    params(("id" = String, Path), ("host" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_manual_webhook_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, host)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let host = ManualWebhookHost::parse(&host)
        .ok_or_else(|| ApiError::NotFound(format!("unknown webhook host {host}")))?;
    let app = application_of(&state, &id).await?;

    let mut active: ActiveModel = app.into();
    assign_secret(&mut active, host, None);
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(serde_json::json!({
        "id": id,
        "provider": host.name(),
        "configured": false,
    })))
}
