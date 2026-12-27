//! GitHub-specific webhook and token endpoints.

#![allow(missing_docs, clippy::cast_sign_loss)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::git_provider::{self, GitProviderTestResponse, detail_of};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::preview::ForkVerdict;
use oxploy_infra::db::entities::application::Model as ApplicationModel;
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_infra::db::entities::{azure_devops, gitea, github, gitlab};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use tracing::instrument;

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Verify a GitHub webhook `X-Hub-Signature-256` header against the raw
/// request body (wiring-fixes task 12).
///
/// GitHub signs webhooks with HMAC-SHA256 when a webhook secret is
/// configured. Returns `Ok(())` when the signature matches (or the header is
/// absent and no secret is enforced), and an error message otherwise.
fn verify_github_signature(
    signature_header: Option<&str>,
    secret: &str,
    body: &[u8],
) -> Result<(), String> {
    let Some(header) = signature_header else {
        return Err("missing X-Hub-Signature-256 header".to_owned());
    };
    let Some(hex_sig) = header.strip_prefix("sha256=") else {
        return Err("malformed X-Hub-Signature-256 header".to_owned());
    };

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| format!("invalid hmac key: {e}"))?;
    mac.update(body);
    let computed = mac.finalize().into_bytes();
    let computed_hex: String = hex::encode(computed);

    // Constant-time-ish comparison via length + byte equality on hex strings.
    if computed_hex.len() == hex_sig.len()
        && computed_hex.bytes().zip(hex_sig.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    {
        Ok(())
    } else {
        Err("webhook signature mismatch".to_owned())
    }
}

/// GitHub provider response item.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GithubProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub created_at: String,
}

/// List GitHub App installations.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/installations",
    operation_id = "github_list_github_installations",
    tag = "github",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<GithubProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_github_installations(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GithubProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let organization_id = git_provider::caller_organization(&state.db, &auth).await;
    let items: Vec<GithubProviderResponse> =
        oxploy_infra::db::services::infra::find_all_git_providers(&state.db)
            .await?
            .into_iter()
            .filter(|p| git_provider::may_use(&auth, p, &organization_id))
            .filter(|p| {
                matches!(
                    p.provider_type,
                    oxploy_infra::db::entities::enums::GitProviderType::Github
                )
            })
            .map(|p| GithubProviderResponse {
                id: p.git_provider_id,
                name: p.name,
                provider_type: format!("{:?}", p.provider_type).to_lowercase(),
                created_at: p.created_at,
            })
            .collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for a GitHub webhook payload.
#[derive(Debug, serde::Deserialize)]
pub struct GithubWebhookRequest {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Handle incoming GitHub webhooks.
///
/// Public endpoint (no session auth — git servers cannot authenticate);
/// integrity is enforced via the `X-Hub-Signature-256` HMAC when a webhook
/// secret is configured on any GitHub provider (wiring-fixes task 12). A push
/// that no secret of a GitHub App signed may be signed with the manual
/// secret of an application with no connected account, which deploys that
/// application alone (GIT-014, [`super::manual_webhook`]); one signed with
/// none of theirs is `401` with no deploy. A `pull_request` signed with a
/// manual secret queues a preview of the applications whose secret signed it
/// and takes one down when it closes, asking no GitHub account
/// (GIT-026); one signed with none of theirs is `401` with none.
///
/// Accepts either GitHub's native delivery format (raw event payload +
/// `X-GitHub-Event` header) or the oxploy envelope `{event, payload}`.
///
/// Event handling (notifications-git tasks 2–3/6):
/// - `ping` → acknowledged, no deploy
/// - `push` → skip-ci keyword check, then watch-path-gated deploys for
///   matching applications
/// - `registry_package` → deploy matching docker-source applications
///   (GHCR image pushed)
/// - `pull_request` (opened/synchronize) → preview deployment on the PR
///   branch for applications with previews enabled, those with a `git` source
///   on github.com among them (PRV-026); a closed pull request takes its
///   previews with it
///
/// The delivery is recorded with what this answered
/// ([`super::webhook_delivery`], GIT-019), a refused one as well.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/github/webhook",
    operation_id = "github_github_webhook",
    tag = "github",
    responses((status = OK, body = Object)),
)]
pub async fn github_webhook(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming = super::webhook_delivery::Incoming::read(
        super::manual_webhook::ManualWebhookHost::Github,
        &headers,
        &body,
    );
    let answer = github_webhook_received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

/// What a `pull_request` webhook says of its pull request, as the receiver
/// reads it whether a GitHub App or the manual secret of an application
/// signed it (GIT-026).
pub(crate) struct PullRequestWebhook<'a> {
    /// The action taken on it: `opened`, `synchronize`, `closed` or another.
    pub action: &'a str,
    /// The owner of the repository it is opened against.
    pub owner: &'a str,
    /// The repository.
    pub repository: &'a str,
    /// The branch it is opened against.
    pub base_branch: &'a str,
    /// Its number.
    pub number: u64,
    /// The branch it is opened from.
    pub branch: &'a str,
    /// Its title.
    pub title: &'a str,
    /// Where GitHub serves it.
    pub url: &'a str,
    /// The commit at its head, where GitHub gives it.
    pub head_sha: Option<&'a str>,
    /// Whether it comes from a fork.
    pub from_fork: bool,
    /// Who opened it, as GitHub writes the login.
    pub author: Option<&'a str>,
    /// The host the pull request came from
    /// ([`super::git_provider::push_host`], GIT-065): the one the applications
    /// it queues a preview of, and those whose previews it takes down, are
    /// cloned from. `github.com` where the payload names none.
    pub instance: Option<String>,
}

impl<'a> PullRequestWebhook<'a> {
    /// Read the pull request of the `pull_request` payload of `owner/repo`.
    /// What the payload leaves out is empty.
    fn of(payload: &'a serde_json::Value, owner: &'a str, repository: &'a str) -> Self {
        let pr = payload.get("pull_request").unwrap_or(&serde_json::Value::Null);
        let text =
            |value: Option<&'a serde_json::Value>| value.and_then(|v| v.as_str()).unwrap_or("");
        Self {
            action: text(payload.get("action")),
            owner,
            repository,
            base_branch: text(pr.get("base").and_then(|b| b.get("ref"))),
            number: pr
                .get("number")
                .and_then(|v| v.as_u64())
                .or_else(|| payload.get("number").and_then(|v| v.as_u64()))
                .unwrap_or_default(),
            branch: text(pr.get("head").and_then(|h| h.get("ref"))),
            title: text(pr.get("title")),
            url: text(pr.get("html_url")),
            head_sha: pr.get("head").and_then(|h| h.get("sha")).and_then(|v| v.as_str()),
            from_fork: oxploy_providers::webhook::github_pull_request_from_fork(payload),
            author: pr.get("user").and_then(|u| u.get("login")).and_then(|v| v.as_str()),
            instance: super::git_provider::push_host(
                super::manual_webhook::ManualWebhookHost::Github,
                payload,
            ),
        }
    }

    /// Whether the pull request was closed.
    pub(crate) fn closed(&self) -> bool {
        self.action == "closed" || self.action == "close"
    }

    /// Whether a commit was pushed to it.
    pub(crate) fn opened_or_synchronized(&self) -> bool {
        matches!(self.action, "opened" | "synchronize" | "reopened")
    }
}

/// Carry a GitHub webhook out, as [`github_webhook`] does without recording.
async fn github_webhook_received(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
    // 1. Parse the event + payload.
    let header_event =
        headers.get("x-github-event").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let signature = headers.get("x-hub-signature-256").and_then(|v| v.to_str().ok());

    let parsed: Option<GithubWebhookRequest> =
        serde_json::from_slice::<GithubWebhookRequest>(body).ok();
    let (event, payload) = if let Some(req) = parsed {
        let event = header_event.unwrap_or(req.event);
        (event, req.payload)
    } else {
        let Some(event) = header_event else {
            return Err(ApiError::BadRequest(
                "missing X-GitHub-Event header and body is not an {event,payload} envelope"
                    .to_owned(),
            ));
        };
        let payload: serde_json::Value = serde_json::from_slice(body)
            .map_err(|e| ApiError::BadRequest(format!("invalid webhook payload: {e}")))?;
        (event, payload)
    };

    tracing::info!(github_event = %event, "received GitHub webhook");

    // 2. Verify the HMAC signature when any provider has a webhook secret.
    // Fail-closed stopgap (decider round 6): with no secret configured the
    // endpoint is disabled (503) unless OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true
    // explicitly opts back into the legacy warn-and-accept behavior.
    let secrets = load_github_webhook_secrets(state).await?;
    let app_signed = if secrets.is_empty() {
        false
    } else if body.is_empty() {
        // GitHub always signs non-empty bodies; an empty body with secrets
        // configured cannot be verified.
        return Err(ApiError::BadRequest("empty webhook body".to_owned()));
    } else {
        secrets.iter().any(|secret| verify_github_signature(signature, secret, body).is_ok())
    };

    if !app_signed {
        // A webhook that no secret of a GitHub App signed may be signed with
        // the manual secret of an application with no connected account, which
        // carries it out for that application alone: a push deploys it
        // (GIT-014), and a pull request queues a preview of it, or takes one
        // down when it closes (GIT-026).
        if event == "push"
            && let Some(push) = manual_push_of(&payload)
        {
            let commit_message = oxploy_providers::webhook::push_commit_message(
                oxploy_providers::webhook::GitProvider::Github,
                &payload,
            );
            let changed_files = oxploy_providers::webhook::push_changed_files(
                oxploy_providers::webhook::GitProvider::Github,
                &payload,
            );
            // The host the push came from (GIT-052).
            let instance = super::git_provider::push_host(
                super::manual_webhook::ManualWebhookHost::Github,
                &payload,
            );
            let delivered = super::manual_webhook::deliver(
                state,
                super::manual_webhook::ManualWebhookHost::Github,
                headers,
                body,
                super::manual_webhook::Push {
                    owner: Some(push.0),
                    repository: push.1,
                    branch: push.2,
                    instance: instance.as_deref(),
                },
                &commit_message,
                Some(&changed_files),
            )
            .await?;
            if let super::manual_webhook::Delivered::Answer(answer) = delivered {
                return answer;
            }
        }
        if event == "pull_request"
            && let Some((owner, repository)) = repository_of(&payload)
        {
            let pull_request = PullRequestWebhook::of(&payload, owner, repository);
            let delivered =
                super::manual_webhook::deliver_pull_request(state, headers, body, &pull_request)
                    .await?;
            if let super::manual_webhook::Delivered::Answer(answer) = delivered {
                return answer;
            }
        }
        if !secrets.is_empty() {
            tracing::warn!("GitHub webhook signature verification failed");
            return Err(ApiError::BadRequest("webhook signature verification failed".to_owned()));
        }
        if !super::git_provider::webhook_unsigned_allowed() {
            tracing::warn!(
                "no GitHub webhook secret configured — rejecting webhook (fail-closed stopgap)"
            );
            return Err(super::git_provider::webhook_unsigned_rejected("GitHub"));
        }
        tracing::warn!(
            "no GitHub webhook secret configured — accepting unsigned webhook (configure a \
             GitHub provider webhook secret to enforce HMAC verification)"
        );
    }

    // 3. Ping handshake (notifications-git task 2).
    if event == "ping" {
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "Ping received, webhook is active",
        })));
    }

    if event != "push" && event != "registry_package" && event != "pull_request" {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": event,
            "message": "Only push, registry_package, and pull_request events trigger deploys",
        })));
    }

    // 4. Extract the repository (owner/repo).
    let full_name = payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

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

    // 5. GHCR package push: deploy matching docker-source applications
    // (upstream [refreshToken].ts registry_package handling).
    if event == "registry_package" {
        let triggered = super::git_provider::spawn_matching_deploys_any_branch(
            state,
            "GitHub registry_package",
            payload_owner,
            payload_repo,
        )
        .await?;
        return Ok(Json(serde_json::json!({
            "status": "triggered",
            "triggered_applications": triggered,
            "count": triggered.len(),
        })));
    }

    // 6. Skip-ci keyword gate on the head commit message (task 2).
    let commit_message = oxploy_providers::webhook::push_commit_message(
        oxploy_providers::webhook::GitProvider::Github,
        &payload,
    );
    if oxploy_providers::webhook::has_skip_keyword(&commit_message) {
        return Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
        })));
    }

    // 7. Pull-request previews (task 6).
    if event == "pull_request" {
        let pr = PullRequestWebhook::of(&payload, payload_owner, payload_repo);

        // A closed pull request takes its previews with it (P05.S06, PRV-004):
        // those of the applications of its own instance (GIT-065).
        if pr.closed() {
            let outcome = super::preview_deployment::close_pull_request_previews(
                state,
                pr.owner,
                pr.repository,
                pr.instance.as_deref(),
                pr.number,
            )
            .await?;
            return Ok(outcome.answered(None));
        }
        if !pr.opened_or_synchronized() {
            return Ok(Json(serde_json::json!({
                "status": "ignored",
                "action": pr.action,
                "message": "Only opened/synchronize pull requests trigger preview deploys, and closed ones remove them",
            })));
        }

        // The head of a pull request from a fork is on no branch of the base
        // repository: its preview is built from this commit (PRV-014). Only the
        // applications of the host it came from get one (GIT-065).
        let spawn = super::git_provider::spawn_matching_previews(
            state,
            "github",
            pr.owner,
            pr.repository,
            pr.base_branch,
            pr.instance.as_deref(),
            pr.number,
            pr.branch,
            pr.title,
            pr.url,
            pr.head_sha,
            pr.from_fork,
            pr.author,
            super::git_provider::Vouched::App,
        )
        .await?;

        // What the pull request is told: the previews that started and where
        // they answer, and each one skipped or blocked. Best-effort through
        // the GitHub account whose App installation may act on the repository
        // on the host it came from (PRV-025, GIT-070); it never blocks the
        // answer.
        if !spawn.comments.is_empty() {
            let state = state.clone();
            let owner = pr.owner.to_owned();
            let repo = pr.repository.to_owned();
            let came_from = pr.instance.clone();
            let comments = spawn.comments.clone();
            tokio::spawn(async move {
                post_pr_comments(&state, &owner, &repo, came_from.as_deref(), pr.number, &comments)
                    .await;
            });
        }

        return Ok(spawn.answered(None));
    }

    // 8. Push: branch extraction + changed files for watch-path gating.
    let ref_str = payload.get("ref").and_then(|v| v.as_str()).unwrap_or("");
    let branch = ref_str.strip_prefix("refs/heads/").unwrap_or(ref_str);

    tracing::info!(full_name = %full_name, branch = %branch, "GitHub push webhook");

    let changed_files = oxploy_providers::webhook::push_changed_files(
        oxploy_providers::webhook::GitProvider::Github,
        &payload,
    );

    // The host the push came from (GIT-052).
    let instance =
        super::git_provider::push_host(super::manual_webhook::ManualWebhookHost::Github, &payload);

    let triggered = super::git_provider::spawn_matching_deploys(
        state,
        "GitHub",
        super::manual_webhook::ManualWebhookHost::Github,
        &super::manual_webhook::Push {
            owner: Some(payload_owner),
            repository: payload_repo,
            branch,
            instance: instance.as_deref(),
        },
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

/// The owner and the repository a payload names as `owner/repository`: `None`
/// where it names none so.
fn repository_of(payload: &serde_json::Value) -> Option<(&str, &str)> {
    let full_name =
        payload.get("repository").and_then(|r| r.get("full_name")).and_then(|v| v.as_str())?;
    full_name.split_once('/')
}

/// The owner, the repository and the branch a push payload names, for
/// [`super::manual_webhook::deliver`].
fn manual_push_of(payload: &serde_json::Value) -> Option<(&str, &str, &str)> {
    let (owner, repo) = repository_of(payload)?;
    let r#ref = payload.get("ref").and_then(|v| v.as_str()).unwrap_or("");
    Some((owner, repo, r#ref.strip_prefix("refs/heads/").unwrap_or(r#ref)))
}

/// The GitHub account whose App installation speaks for a repository of an
/// application, with the client of that installation.
///
/// It is the account the application names by `github_id`; where that one is
/// gone or its client cannot be built, the first account whose client can be
/// built among those on the host of the application alone (GIT-073): the pages
/// of the GitHub of the account it names, and GitHub's own where it names none
/// or the account is gone ([`application_pages`]), read as the pages of an
/// account are read against the host a pull request came from
/// ([`on_came_from`]). So the repository of an application is asked of GitHub
/// through an account of its own instance alone, and never of another instance
/// under the same names. `key` is the data key the private key of an account
/// is stored under.
///
/// The error says that no account is configured on that host where none is, and
/// else why the last account taken could not be used.
pub(crate) async fn repository_account(
    key: Option<&Vec<u8>>,
    db: &sea_orm::DatabaseConnection,
    app: Option<&ApplicationModel>,
) -> Result<(String, oxploy_providers::GitHubClient), String> {
    let accounts = github_accounts(db).await?;
    let pages = application_pages(app, &accounts);
    let none = if accounts.is_empty() {
        "no GitHub App is configured".to_owned()
    } else {
        format!("no GitHub App is configured on {pages}")
    };
    account_among(key, &accounts, app, |account| on_came_from(account, Some(pages)), &none)
}

/// The host of an application that goes by a GitHub account: the pages of the
/// GitHub of the account it names among `accounts`
/// ([`oxploy_jobs::deploy::github_pages_of`]), and GitHub's own where it names
/// none or its account is gone, as a pull request on github.com then finds the
/// application ([`SourceHosts::pages_of`], GIT-065).
fn application_pages<'a>(app: Option<&ApplicationModel>, accounts: &'a [github::Model]) -> &'a str {
    app.and_then(|app| {
        accounts.iter().find(|account| Some(account.github_id.as_str()) == app.github_id.as_deref())
    })
    .map_or(GITHUB_PAGES, |account| {
        oxploy_jobs::deploy::github_pages_of(&account.github_url).unwrap_or(GITHUB_PAGES)
    })
}

/// [`repository_account`] among the accounts `among` takes: the account the
/// application names, else the first of the others that `among` takes whose
/// client can be built. The error says `none` where it takes none, and else why
/// the last it took could not be used.
async fn repository_account_among(
    key: Option<&Vec<u8>>,
    db: &sea_orm::DatabaseConnection,
    app: Option<&ApplicationModel>,
    among: impl Fn(&github::Model) -> bool,
    none: &str,
) -> Result<(String, oxploy_providers::GitHubClient), String> {
    let accounts = github_accounts(db).await?;
    account_among(key, &accounts, app, among, none)
}

/// Every GitHub account that is configured.
async fn github_accounts(db: &sea_orm::DatabaseConnection) -> Result<Vec<github::Model>, String> {
    use sea_orm::EntityTrait;
    github::Entity::find()
        .all(db)
        .await
        .map_err(|e| format!("failed to load the GitHub accounts: {e}"))
}

/// [`repository_account_among`] among `accounts`, which need no reading.
fn account_among(
    key: Option<&Vec<u8>>,
    accounts: &[github::Model],
    app: Option<&ApplicationModel>,
    among: impl Fn(&github::Model) -> bool,
    none: &str,
) -> Result<(String, oxploy_providers::GitHubClient), String> {
    let own = |account: &github::Model| {
        app.is_some_and(|app| Some(account.github_id.as_str()) == app.github_id.as_deref())
    };
    let mut ordered: Vec<&github::Model> = accounts.iter().filter(|a| own(a)).collect();
    ordered.extend(accounts.iter().filter(|a| !own(a)));
    let mut last = none.to_owned();
    for account in ordered.into_iter().filter(|account| own(account) || among(account)) {
        match installation_client(key, account) {
            Ok(client) => return Ok((account.github_id.clone(), client)),
            Err(e) => last = detail_of(&e),
        }
    }
    Err(last)
}

/// The client of the GitHub App installation that speaks for a repository
/// of an application ([`repository_account`]).
pub(crate) async fn repository_client(
    key: Option<&Vec<u8>>,
    db: &sea_orm::DatabaseConnection,
    app: Option<&ApplicationModel>,
) -> Result<oxploy_providers::GitHubClient, String> {
    repository_account(key, db, app).await.map(|(_, client)| client)
}

/// Leave `comments` on pull request `pr_number` of `owner/repo`, come from the
/// host `came_from`, each through the GitHub account whose App installation may
/// act on the repository of the pull request on that host
/// ([`webhook_account`], PRV-025, GIT-070).
///
/// Nothing is returned: what goes wrong goes to the log, once for the account
/// and once for each comment, since a comment is never the reason a deploy
/// fails.
pub(crate) async fn post_pr_comments(
    state: &AppState,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    pr_number: u64,
    comments: &[String],
) {
    let full_name = format!("{owner}/{repo}");
    let (owner, repo) = match split_repo(&full_name) {
        Ok(segments) => segments,
        Err(e) => {
            tracing::warn!(error = %detail_of(&e), "the comments of a pull request are not left");
            return;
        }
    };
    let account = match webhook_account(state, owner, repo, came_from, pr_number).await {
        Ok(account) => account,
        Err(e) => {
            tracing::warn!(
                owner,
                repo,
                pr_number,
                error = %detail_of(&e),
                "the comments of a pull request are not left"
            );
            return;
        }
    };
    for body in comments {
        if let Err(e) = account.client.post_issue_comment(owner, repo, pr_number, body).await {
            tracing::warn!(
                owner,
                repo,
                pr_number,
                error = %e,
                "failed to post a comment on a pull request"
            );
        }
    }
}

/// A login, an owner or a repository name that can go into the path of a
/// request to GitHub.
fn plain_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && segment.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// What a pull request from a fork gets of an application, and what its
/// author is (P05.S06, PRV-007, PRV-009 and PRV-015).
#[derive(Debug)]
pub(crate) struct ForkPreview {
    /// Why the pull request gets no preview, when it gets none.
    pub blocked: Option<String>,
    /// Whether GitHub says the author may write to the repository.
    ///
    /// When it does not, or could not be asked, the preview is built with the
    /// `previewEnv` overlay alone and none of the application's build secrets
    /// and build args (PRV-015).
    pub author_is_collaborator: bool,
}

/// The login of who opened a pull request, as GitHub is asked of it: a login
/// that can go into the path of a request, else `unknown`.
fn author_login(author: Option<&str>) -> &str {
    author.filter(|login| plain_segment(login)).unwrap_or("unknown")
}

/// Say whether a pull request from a fork gets a preview of the application,
/// and whether its author is a collaborator of the repository, for a webhook
/// come from the host `came_from`.
///
/// `author` is who opened it. GitHub is always asked, through the App
/// installation that speaks for the repository, what the author may do there:
/// the answer says both whether the fork is built and what its build is given.
/// The installation is the account the application names, or where it names
/// none, the one whose installation may act on the repository of the pull
/// request among the accounts of its host ([`webhook_account`], PRV-025,
/// GIT-070).
/// The application's `previewRequireCollaboratorPermissions` off builds every
/// fork, as Dokploy does without it; when GitHub cannot then be asked the fork
/// is still built, of an author that counts as no collaborator, so nothing of
/// the application's reaches its build. Any other application builds nothing
/// then, because the preview would be built with the application's
/// environment. What stands is in the words of
/// [`oxploy_domain::preview::fork_pull_request_verdict`].
pub(crate) async fn fork_preview(
    state: &AppState,
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    pr_number: u64,
    author: Option<&str>,
) -> ForkPreview {
    let login = author_login(author);
    let client = if names_account(app) {
        repository_client(state.encryption_key.as_deref(), &state.db, Some(app)).await
    } else {
        webhook_account(state, owner, repo, came_from, pr_number)
            .await
            .map(|account| account.client)
            .map_err(|e| detail_of(&e))
    };
    let permission = match client {
        Ok(client) => permission_through(&client, owner, repo, login).await,
        Err(e) => Err(e),
    };
    fork_verdict(app, owner, repo, login, permission)
}

/// [`fork_preview`] for a preview made by hand or deployed again, with GitHub
/// asked of the author through `client` alone: the App installation that
/// answered of the pull request ([`pull_request_of`]), and no other account
/// where that one cannot say (PRV-023).
pub(crate) async fn fork_preview_through(
    client: &oxploy_providers::GitHubClient,
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    author: Option<&str>,
) -> ForkPreview {
    let login = author_login(author);
    let permission = permission_through(client, owner, repo, login).await;
    fork_verdict(app, owner, repo, login, permission)
}

/// [`fork_preview`] where GitHub is asked nothing (GIT-026): the webhook is
/// signed with the manual GitHub secret of applications that name no account,
/// so there is no App installation to ask through what `author` may do in
/// `owner/repo`. What stands is what stands where GitHub cannot be asked
/// ([`fork_unsaid`]).
pub(crate) fn fork_preview_unasked(
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    author: Option<&str>,
) -> ForkPreview {
    fork_unsaid(
        app,
        owner,
        repo,
        author_login(author),
        "it was not asked: the webhook is signed with the manual secret of an application that \
         names no GitHub account",
    )
}

/// What GitHub says `username` may do in `owner/repo`, asked through
/// `client`: `admin`, `write` or `read`; `None` when the user is no
/// collaborator of it.
async fn permission_through(
    client: &oxploy_providers::GitHubClient,
    owner: &str,
    repo: &str,
    username: &str,
) -> Result<Option<String>, String> {
    let full_name = format!("{owner}/{repo}");
    let (owner, repo) = split_repo(&full_name).map_err(|e| detail_of(&e))?;
    client.collaborator_permission(owner, repo, username).await.map_err(|e| e.to_string())
}

/// What a pull request from a fork gets of an application, once GitHub has
/// said what its author may do in the repository, or has failed to. `author`
/// is the login GitHub was asked of.
fn fork_verdict(
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    author: &str,
    permission: Result<Option<String>, String>,
) -> ForkPreview {
    let permission = match permission {
        Ok(permission) => permission,
        Err(e) => {
            tracing::warn!(
                application_id = %app.application_id,
                error = %e,
                "GitHub could not say what the author of a pull request may do in the repository"
            );
            return fork_unsaid(app, owner, repo, author, &e);
        }
    };
    let repository = format!("{owner}/{repo}");
    let author_is_collaborator =
        oxploy_domain::preview::author_is_collaborator(permission.as_deref());
    match oxploy_domain::preview::fork_pull_request_verdict(
        &repository,
        author,
        app.preview_require_collaborator_permissions,
        app.is_pr_deployments_public_enabled == Some(true),
        permission.as_deref(),
    ) {
        ForkVerdict::Build => ForkPreview { blocked: None, author_is_collaborator },
        ForkVerdict::Blocked(reason) => {
            ForkPreview { blocked: Some(reason), author_is_collaborator }
        }
    }
}

/// What a pull request from a fork gets of an application where GitHub has
/// not said what its author may do in the repository, `why` being why it has
/// not (PRV-015).
///
/// The application's `previewRequireCollaboratorPermissions` off builds every
/// fork, of an author that counts as no collaborator, so nothing of the
/// application's reaches its build. Any other application builds nothing,
/// because the preview would be built with the application's environment.
fn fork_unsaid(
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    author: &str,
    why: &str,
) -> ForkPreview {
    if app.preview_require_collaborator_permissions == Some(false) {
        return ForkPreview { blocked: None, author_is_collaborator: false };
    }
    ForkPreview {
        blocked: Some(format!(
            "GitHub could not say whether its author @{author} is a collaborator of \
             {owner}/{repo} ({why}), so the pull request is treated as one from outside"
        )),
        author_is_collaborator: false,
    }
}

/// The repository of a GitHub application, as the two segments GitHub is
/// asked for.
///
/// The error says that the application names none, or one GitHub would not
/// take in the path of a request.
pub(crate) fn application_repository(app: &ApplicationModel) -> Result<(&str, &str), ApiError> {
    let (owner, repo) =
        (app.owner.as_deref().unwrap_or(""), app.repository.as_deref().unwrap_or(""));
    split_repo(&format!("{owner}/{repo}")).map_err(|_| {
        ApiError::Conflict(format!(
            "the application {} names no GitHub repository as owner/repository, so GitHub \
             cannot be asked what the head of its pull request is",
            app.name
        ))
    })?;
    Ok((owner, repo))
}

/// A GitHub account with the client of its App installation: what GitHub was
/// asked through, and what a job names as the account a clone takes a token of.
pub(crate) struct RepositoryAccount {
    /// The id of the account, as `github_id` on a job names it (PRV-022).
    pub github_id: String,
    /// The client of the App installation of the account.
    pub client: oxploy_providers::GitHubClient,
}

/// Whether the App of an account is on GitHub's own, as opposed to GitHub
/// Enterprise: only such an installation can read a repository on github.com.
pub(crate) fn on_github_itself(account: &github::Model) -> bool {
    oxploy_providers::github_app::api_base_of(&account.github_url)
        == oxploy_providers::github_app::GITHUB_API_BASE
}

/// Whether the App of an account is on the host `came_from` names, as the
/// pages of a GitHub (GIT-070): those of the host a pull request came from, as
/// the pages of the account an application names have to for a pull request of
/// that host to queue its preview
/// ([`super::git_provider::application_of_pull_request`], GIT-065), or those
/// of the GitHub of an application whose account is gone or cannot be used,
/// which is asked of GitHub through an account of that host alone
/// ([`repository_account`], GIT-073).
///
/// The pages are GitHub's own where `github_url` names GitHub itself or
/// nothing, and else those of the GitHub it names (GIT-029). An account whose
/// pages name no host is on none, and a pull request that names none finds no
/// account.
fn on_came_from(account: &github::Model, came_from: Option<&str>) -> bool {
    super::git_provider::pages_on_push_host(
        oxploy_jobs::deploy::github_pages_of(&account.github_url).unwrap_or(GITHUB_PAGES),
        came_from,
    )
}

/// Whether an application goes by a GitHub account of its own: the one its
/// `github_id` names, which its deploys clone through.
///
/// A `git` source clones from its `custom_git_url` and never through the
/// account its row may still name, so it goes by none.
fn names_account(app: &ApplicationModel) -> bool {
    app.github_id.as_deref().is_some_and(|id| !id.is_empty())
        && !matches!(app.source_type, oxploy_infra::db::entities::enums::SourceType::Git)
}

/// Why no GitHub account answered of a pull request asked of in turn
/// ([`pull_request_in_turn`]).
#[derive(Debug)]
enum NoAnswer {
    /// No account could be asked, or one that was asked failed for another
    /// reason than `404`: what went wrong, account by account.
    Unaskable(String),
    /// Every account asked answered `404`.
    Unknown,
}

/// Ask of the pull request `pr_number` of `owner/repo` through each GitHub
/// account on GitHub's own in turn until one answers, the accounts `own`
/// names first, and give what GitHub said with the account that said it
/// (PRV-023).
///
/// GitHub answers `404` of a repository the installation may not read, so the
/// account that answers is the one whose installation may read it. An account
/// whose client cannot be built, or that fails for any other reason, does not
/// end the asking: the next is asked, and where none answered it is what the
/// error says. `404` is the answer only where every account asked gave it.
///
/// `owner` and `repo` are the two segments GitHub is asked for.
async fn pull_request_in_turn(
    state: &AppState,
    own: impl Fn(&github::Model) -> bool,
    ask: &(dyn Fn(&github::Model) -> bool + Sync),
    owner: &str,
    repo: &str,
    pr_number: u64,
) -> Result<(oxploy_providers::github::PullRequest, RepositoryAccount), NoAnswer> {
    let accounts = github::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| NoAnswer::Unaskable(format!("failed to load the GitHub accounts: {e}")))?;
    let mut ordered: Vec<&github::Model> = accounts.iter().filter(|a| own(a)).collect();
    ordered.extend(accounts.iter().filter(|a| !own(a)));

    let mut asked = 0;
    let mut refused = Vec::new();
    let mut failed = Vec::new();
    for account in ordered.into_iter().filter(|account| ask(account)) {
        asked += 1;
        let client = match installation_client(state.encryption_key.as_deref(), account) {
            Ok(client) => client,
            Err(e) => {
                failed.push((account.github_id.as_str(), detail_of(&e)));
                continue;
            }
        };
        match client.pull_request(owner, repo, pr_number).await {
            Ok(pull_request) => {
                return Ok((
                    pull_request,
                    RepositoryAccount { github_id: account.github_id.clone(), client },
                ));
            }
            Err(oxploy_providers::ProviderError::NotFound { .. }) => {
                refused.push(account.github_id.as_str());
            }
            Err(e) => failed.push((account.github_id.as_str(), e.to_string())),
        }
    }
    if !failed.is_empty() {
        for (github_id, why) in &failed {
            tracing::warn!(
                github_id = %github_id,
                error = %why,
                "GitHub could not be asked of a pull request through a GitHub account"
            );
        }
        let why = failed
            .iter()
            .map(|(github_id, why)| format!("through {github_id}: {why}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(NoAnswer::Unaskable(why));
    }
    if asked == 0 {
        let why = if accounts.is_empty() {
            "no GitHub App is configured"
        } else {
            "no GitHub App is configured for github.com"
        };
        return Err(NoAnswer::Unaskable(why.to_owned()));
    }
    tracing::debug!(
        accounts = refused.len(),
        "no GitHub App installation may read the repository of a pull request"
    );
    Err(NoAnswer::Unknown)
}

/// What GitHub says of the pull request `pr_number` of `owner/repo`, for a
/// preview made by hand or deployed again (PRV-017), and the GitHub account
/// it was asked through.
///
/// An application that goes by a GitHub account of its own, as one with a
/// `github` source does, is asked through the App installation of that account
/// alone ([`repository_account`]). Any other application names no account to
/// go by, and is asked through the accounts on GitHub's own in turn until one
/// answers of the pull request (PRV-023, [`pull_request_in_turn`]): GitHub
/// answers `404` of a repository the installation may not read, so the account
/// that answers is the one whose installation may read it. That account, and
/// no other, is asked what the author of a fork may do
/// ([`fork_preview_through`]).
///
/// The error says why GitHub could not be asked, or that it knows no such
/// pull request. It says the latter only where every account asked did.
/// [`pull_request_of`] with the accounts to ask given instead of only
/// those on GitHub itself: the seam the in-crate tests ask through a
/// fake enterprise account with. Production asks through
/// [`on_github_itself`] alone, as documented there.
pub(crate) async fn pull_request_of_with(
    state: &AppState,
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    pr_number: u64,
    ask: &(dyn Fn(&github::Model) -> bool + Sync),
) -> Result<(oxploy_providers::github::PullRequest, RepositoryAccount), ApiError> {
    let repository = format!("{owner}/{repo}");
    let unaskable = |why: String| {
        ApiError::Upstream(format!(
            "GitHub could not be asked what the head of pull request {pr_number} of {repository} \
             is: {why}"
        ))
    };

    if names_account(app) {
        let (github_id, client) =
            repository_account(state.encryption_key.as_deref(), &state.db, Some(app))
                .await
                .map_err(unaskable)?;
        let pull_request = client
            .pull_request(owner, repo, pr_number)
            .await
            .map_err(|e| no_pull_request(pr_number, &repository, e))?;
        return Ok((pull_request, RepositoryAccount { github_id, client }));
    }

    pull_request_in_turn(
        state,
        |account: &github::Model| Some(account.github_id.as_str()) == app.github_id.as_deref(),
        ask,
        owner,
        repo,
        pr_number,
    )
    .await
    .map_err(|no_answer| match no_answer {
        NoAnswer::Unaskable(why) => unaskable(why),
        NoAnswer::Unknown => ApiError::NotFound(format!(
            "GitHub knows no pull request {pr_number} of {repository} that the App installation of \
             any configured GitHub account may read"
        )),
    })
}

/// The GitHub account a webhook speaks through for the pull request
/// `pr_number` of `owner/repo`, come from the host `came_from`: the one whose
/// App installation may act on the repository (PRV-025).
///
/// The applications of the repository are those of that host alone, as a closed
/// pull request takes their previews down
/// ([`super::git_provider::application_of_repository`], GIT-065), and no
/// account on another instance is asked (GIT-070): so a pull request to
/// `acme/api` on github.com is asked through no account on GitHub Enterprise
/// Server, whatever `github` application of `acme/api` names one there.
///
/// It is the account an application of the repository names, as
/// [`repository_account`] finds it among the accounts of that host. Where none
/// does, the accounts on GitHub's own are asked of the pull request in turn
/// until one answers, as a preview made by hand is asked
/// ([`pull_request_in_turn`], PRV-023); those the rows of the repository still
/// name are asked first. Those are of the host the pull request came from
/// wherever this is reached, since an application of another host that is
/// matched names an account: a pull request of another host, or one that names
/// none, is then asked of none, and the error says so.
///
/// It is also the account the preview of an application with a `git` source on
/// github.com is queued with, whose clone takes a token of it (PRV-026).
///
/// The error says why GitHub could not be asked, or that no installation may
/// read the repository.
pub(crate) async fn webhook_account(
    state: &AppState,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    pr_number: u64,
) -> Result<RepositoryAccount, ApiError> {
    webhook_account_with(state, owner, repo, came_from, pr_number, &on_github_itself).await
}

/// [`webhook_account`] with the accounts to ask given instead of only
/// those on GitHub itself: the seam the in-crate tests ask through a
/// fake enterprise account with. Production asks through
/// [`on_github_itself`] alone, as documented there.
pub(crate) async fn webhook_account_with(
    state: &AppState,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    pr_number: u64,
    ask: &(dyn Fn(&github::Model) -> bool + Sync),
) -> Result<RepositoryAccount, ApiError> {
    let full_name = format!("{owner}/{repo}");
    let (owner, repo) = split_repo(&full_name)?;
    let applications = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let hosts = super::git_provider::github_source_hosts(state, &applications).await?;
    let apps: Vec<ApplicationModel> = applications
        .into_iter()
        .filter(|app| {
            super::git_provider::application_of_repository(app, owner, repo, came_from, &hosts)
        })
        .collect();
    if let Some(app) = apps.iter().find(|app| names_account(app)) {
        let (github_id, client) = repository_account_among(
            state.encryption_key.as_deref(),
            &state.db,
            Some(app),
            |account| on_came_from(account, came_from),
            "no GitHub App is configured on the host the pull request came from",
        )
        .await
        .map_err(ApiError::Upstream)?;
        return Ok(RepositoryAccount { github_id, client });
    }
    if !super::git_provider::pages_on_push_host(GITHUB_PAGES, came_from) {
        return Err(ApiError::Upstream(format!(
            "GitHub could not be asked of pull request {pr_number} of {full_name}: no application \
             of the repository on the host the pull request came from names a GitHub account"
        )));
    }
    pull_request_in_turn(
        state,
        |account: &github::Model| {
            apps.iter().any(|app| Some(account.github_id.as_str()) == app.github_id.as_deref())
        },
        ask,
        owner,
        repo,
        pr_number,
    )
    .await
    .map_err(|no_answer| match no_answer {
        NoAnswer::Unaskable(why) => ApiError::Upstream(format!(
            "GitHub could not be asked of pull request {pr_number} of {full_name}: {why}"
        )),
        NoAnswer::Unknown => ApiError::NotFound(format!(
            "no App installation of a configured GitHub account may read the repository of pull \
             request {pr_number} of {full_name}"
        )),
    })
    .map(|(_, account)| account)
}

/// Why GitHub, asked of the pull request `pr_number` of `repository` through
/// one account, said nothing of it.
fn no_pull_request(
    pr_number: u64,
    repository: &str,
    e: oxploy_providers::ProviderError,
) -> ApiError {
    match e {
        oxploy_providers::ProviderError::NotFound { .. } => ApiError::NotFound(format!(
            "GitHub knows no pull request {pr_number} of {repository} that its App \
             installation may read"
        )),
        e => ApiError::Upstream(format!(
            "GitHub could not say what the head of pull request {pr_number} of {repository} \
             is: {e}"
        )),
    }
}

/// Load all configured GitHub webhook secrets for HMAC verification.
///
/// The manifest flow stores a secret encrypted, so each is read back under
/// the data key. An account whose secret cannot be read is left out with a
/// warning: a webhook signed with it is refused, and those of the other
/// accounts are still checked.
async fn load_github_webhook_secrets(state: &AppState) -> Result<Vec<String>, ApiError> {
    use sea_orm::EntityTrait;
    let key = state.encryption_key.as_deref();
    let providers = oxploy_infra::db::entities::github::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load github providers: {e}")))?;
    let mut secrets = Vec::new();
    for provider in providers {
        let Some(stored) = provider.github_webhook_secret.as_deref().filter(|s| !s.is_empty())
        else {
            continue;
        };
        match crate::crypto::decrypt_value(key, stored) {
            Ok(secret) => secrets.push(secret),
            Err(e) => tracing::warn!(
                github_id = %provider.github_id,
                error = %e,
                "the GitHub webhook secret of an account cannot be read; it is left out"
            ),
        }
    }
    Ok(secrets)
}

/// A GitHub repository in the panel's repository picker.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GithubRepositoryItem {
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

/// Repositories visible to the configured GitHub App installations.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct GithubRepositoriesResponse {
    /// The repositories that were listed.
    pub repositories: Vec<GithubRepositoryItem>,
    /// How many repositories there are.
    pub total: usize,
}

/// Query parameters for listing GitHub repositories.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListGithubReposParams {
    /// Items per page.
    #[serde(default = "default_github_per_page")]
    pub per_page: i64,
}

fn default_github_per_page() -> i64 {
    30
}

/// List GitHub repositories visible to the configured GitHub App
/// installation (notifications-git task 4 — parity with the other three
/// providers' repo pickers).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/repositories",
    operation_id = "github_list_repositories",
    tag = "github",
    params(ListGithubReposParams),
    responses((status = OK, body = GithubRepositoriesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGithubReposParams>,
    State(state): State<AppState>,
) -> Result<Json<GithubRepositoriesResponse>, ApiError> {
    use sea_orm::EntityTrait;
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::entities::github::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load github providers: {e}")))?;

    let mut all_repos = Vec::new();
    for p in &providers {
        match git_provider::provider_for_use(&state.db, &auth, &p.git_provider_id).await {
            Ok(_) => {}
            Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => continue,
            Err(error) => return Err(error),
        }
        let Ok(client) = installation_client(state.encryption_key.as_deref(), p) else {
            continue;
        };
        match client.list_repositories(params.per_page.clamp(1, 100) as u32).await {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(GithubRepositoryItem {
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
                tracing::warn!(provider = %p.github_id, error = %e, "GitHub repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(GithubRepositoriesResponse { repositories: all_repos, total }))
}

/// The GitHub account of a git provider, by the provider's id.
///
/// `db` is the connection, or the transaction that holds the row of the
/// provider while its account is written (GIT-032).
pub(crate) async fn account_of(
    db: &(impl sea_orm::ConnectionTrait + Send),
    provider_id: &str,
) -> Result<Option<github::Model>, ApiError> {
    github::Entity::find()
        .filter(github::Column::GitProviderId.eq(provider_id))
        .one(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load the GitHub account: {e}")))
}

/// The pages of GitHub itself, where a `github` source that names no account,
/// or one on GitHub's own, has its links.
pub(crate) const GITHUB_PAGES: &str = "https://github.com";

/// Where a `gitlab` source that names no account, or whose account is gone,
/// is cloned from, and so where it is linked (GIT-038).
pub(crate) const GITLAB_PAGES: &str = "https://gitlab.com";

/// Where every `bitbucket` source is cloned from, whatever account it names,
/// and so where it is linked (GIT-038).
pub(crate) const BITBUCKET_PAGES: &str = "https://bitbucket.org";

/// The source of an application or of a compose, as the link of its repository
/// and the address of its pull requests read it (GIT-033, GIT-038), with the
/// account of its host whose instance they stand on.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RepositorySource<'a> {
    /// A `github` source and the GitHub account it names.
    Github(Option<&'a str>),
    /// A `gitlab` source and the GitLab account it names.
    Gitlab(Option<&'a str>),
    /// A `gitea` source and the Gitea account it names.
    Gitea(Option<&'a str>),
    /// A `bitbucket` source: cloned from bitbucket.org whatever account it
    /// names, so its links need no account.
    Bitbucket,
    Azure(Option<&'a str>),
    /// A `git` source, which clones the URL it names alone.
    Git,
    /// A source that clones no repository: `docker`, `drop` and `dockerfile`
    /// for an application, `raw` for a compose.
    NoRepository,
}

impl<'a> From<&'a ApplicationModel> for RepositorySource<'a> {
    fn from(app: &'a ApplicationModel) -> Self {
        use oxploy_infra::db::entities::enums::SourceType;
        match app.source_type {
            SourceType::Github => Self::Github(app.github_id.as_deref()),
            SourceType::Gitlab => Self::Gitlab(app.gitlab_id.as_deref()),
            SourceType::Gitea => Self::Gitea(app.gitea_id.as_deref()),
            SourceType::Bitbucket => Self::Bitbucket,
            SourceType::Azure => Self::Azure(app.azure_devops_id.as_deref()),
            SourceType::Git => Self::Git,
            SourceType::Docker | SourceType::Drop | SourceType::Dockerfile => Self::NoRepository,
        }
    }
}

impl<'a> From<&'a oxploy_infra::db::entities::compose::Model> for RepositorySource<'a> {
    fn from(compose: &'a oxploy_infra::db::entities::compose::Model) -> Self {
        use oxploy_infra::db::entities::enums::SourceTypeCompose;
        match compose.source_type {
            SourceTypeCompose::Github => Self::Github(compose.github_id.as_deref()),
            SourceTypeCompose::Gitlab => Self::Gitlab(compose.gitlab_id.as_deref()),
            SourceTypeCompose::Gitea => Self::Gitea(compose.gitea_id.as_deref()),
            SourceTypeCompose::Bitbucket => Self::Bitbucket,
            SourceTypeCompose::Azure => Self::Azure(compose.azure_devops_id.as_deref()),
            SourceTypeCompose::Git => Self::Git,
            SourceTypeCompose::Raw => Self::NoRepository,
        }
    }
}

/// The hosts the links of sources stand on, by the account each names (GIT-033,
/// GIT-038).
///
/// A link of a source, the `repo_url` of an application or a compose or the
/// address of one of its pull requests, stands on the host its clone goes to. A
/// `github` source is linked on the pages of the GitHub whose API the
/// `github_url` of its account names (`html_base_of`), where its clone goes
/// since GIT-029. A `gitlab` source is linked on the GitLab of its account
/// (`gitlab_url`) and a `gitea` source on the Gitea of its account
/// (`gitea_url`), where the clone of each goes through its account since
/// GIT-025: on the pages everyone reaches, and not on the internal URL the
/// clone may rather go to. A `bitbucket` source is linked on bitbucket.org.
///
/// An account that is gone counts as none. So a `gitlab` source naming none is
/// linked on gitlab.com, as its clone goes there, and a `gitea` source naming
/// none on no host, for its clone goes to none there is.
#[derive(Debug, Default)]
pub(crate) struct SourceHosts {
    /// The pages of each `github` account, where it is on another GitHub than
    /// GitHub's own.
    github: HashMap<String, String>,
    /// The GitLab of each `gitlab` account.
    gitlab: HashMap<String, String>,
    /// The Gitea of each `gitea` account.
    gitea: HashMap<String, String>,
    azure: HashMap<String, String>,
}

impl SourceHosts {
    /// The hosts of the accounts the `sources` name, each host in one query.
    ///
    /// # Errors
    ///
    /// [`ApiError::Internal`] when an account could not be read.
    pub(crate) async fn read(
        db: &sea_orm::DatabaseConnection,
        sources: impl IntoIterator<Item = RepositorySource<'_>>,
    ) -> Result<Self, ApiError> {
        let mut ids: [HashSet<String>; 4] = Default::default();
        for source in sources {
            let (host, id) = match source {
                RepositorySource::Github(id) => (0, id),
                RepositorySource::Gitlab(id) => (1, id),
                RepositorySource::Gitea(id) => (2, id),
                RepositorySource::Azure(id) => (3, id),
                _ => continue,
            };
            if let Some(id) = id.filter(|id| !id.is_empty()) {
                ids[host].insert(id.to_owned());
            }
        }
        let mut hosts = Self::default();
        if !ids[0].is_empty() {
            let accounts = accounts_of::<github::Entity>(
                db,
                github::Column::GithubId,
                std::mem::take(&mut ids[0]),
                "GitHub",
            )
            .await?;
            hosts.github = accounts
                .into_iter()
                .filter_map(|account| {
                    oxploy_jobs::deploy::github_pages_of(&account.github_url)
                        .map(|pages| (account.github_id, pages.to_owned()))
                })
                .collect();
        }
        if !ids[1].is_empty() {
            let accounts = accounts_of::<gitlab::Entity>(
                db,
                gitlab::Column::GitlabId,
                std::mem::take(&mut ids[1]),
                "GitLab",
            )
            .await?;
            hosts.gitlab = accounts
                .into_iter()
                .filter_map(|account| {
                    Some((account.gitlab_id, pages_of_instance(&account.gitlab_url)?))
                })
                .collect();
        }
        if !ids[2].is_empty() {
            let accounts = accounts_of::<gitea::Entity>(
                db,
                gitea::Column::GiteaId,
                std::mem::take(&mut ids[2]),
                "Gitea",
            )
            .await?;
            hosts.gitea = accounts
                .into_iter()
                .filter_map(|account| {
                    Some((account.gitea_id, pages_of_instance(&account.gitea_url)?))
                })
                .collect();
        }
        if !ids[3].is_empty() {
            let accounts = accounts_of::<azure_devops::Entity>(
                db,
                azure_devops::Column::AzureDevopsId,
                std::mem::take(&mut ids[3]),
                "Azure DevOps",
            )
            .await?;
            hosts.azure = accounts
                .into_iter()
                .filter_map(|account| {
                    Some((account.azure_devops_id, pages_of_instance(&account.organization_url)?))
                })
                .collect();
        }
        Ok(hosts)
    }

    /// The host the links of `source` stand on, and `None` where its source
    /// clones no repository or names no host of these ([`Self`]): a `git`
    /// source names its URL alone (GIT-042).
    pub(crate) fn pages_of(&self, source: RepositorySource<'_>) -> Option<&str> {
        match source {
            RepositorySource::Github(id) => {
                Some(id.and_then(|id| self.github.get(id)).map_or(GITHUB_PAGES, String::as_str))
            }
            RepositorySource::Gitlab(id) => {
                Some(id.and_then(|id| self.gitlab.get(id)).map_or(GITLAB_PAGES, String::as_str))
            }
            RepositorySource::Gitea(id) => id.and_then(|id| self.gitea.get(id)).map(String::as_str),
            RepositorySource::Bitbucket => Some(BITBUCKET_PAGES),
            RepositorySource::Azure(id) => id.and_then(|id| self.azure.get(id)).map(String::as_str),
            RepositorySource::Git | RepositorySource::NoRepository => None,
        }
    }
}

/// The accounts among `ids` of the host `host`, by the column `column` that
/// holds their id.
///
/// # Errors
///
/// [`ApiError::Internal`] when the accounts could not be read.
async fn accounts_of<E>(
    db: &sea_orm::DatabaseConnection,
    column: E::Column,
    ids: impl IntoIterator<Item = String>,
    host: &str,
) -> Result<Vec<E::Model>, ApiError>
where
    E: sea_orm::EntityTrait,
{
    E::find()
        .filter(column.is_in(ids))
        .all(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load the {host} accounts: {e}")))
}

/// The pages of an instance a link stands on: its URL with the blanks and the
/// slashes that end it taken off, and `None` where it names none.
fn pages_of_instance(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    (!url.is_empty()).then(|| url.to_owned())
}

/// [`SourceHosts::read`] for one source.
///
/// # Errors
///
/// [`ApiError::Internal`] when the account could not be read.
pub(crate) async fn hosts_of(
    db: &sea_orm::DatabaseConnection,
    source: RepositorySource<'_>,
) -> Result<SourceHosts, ApiError> {
    SourceHosts::read(db, [source]).await
}

/// The address of the repository `app` names, on the host its clone goes to,
/// and `None` where its source clones none (GIT-033, GIT-038), or as its `git`
/// source names it ([`git_repo_url`], GIT-042); as it is written where a
/// `github`, `gitlab`, `gitea` or `bitbucket` source names a URL of its own
/// ([`repo_url_of`], GIT-074, GIT-075).
///
/// The owner and the repository are read as its clone reads them
/// ([`oxploy_jobs::job::HostColumns::of`], GIT-030): the columns of its host
/// where they hold something, and else the shared `owner` and `repository`.
pub(crate) fn application_repo_url(app: &ApplicationModel, hosts: &SourceHosts) -> Option<String> {
    let columns = oxploy_jobs::job::HostColumns::of(app);
    repo_url_of(
        hosts,
        app.into(),
        columns.owner.as_deref().or(app.owner.as_deref()),
        columns.repository.as_deref().or(app.repository.as_deref()),
        app.custom_git_url.as_deref(),
    )
}

/// The address of the repository `compose` names, on the host its clone goes
/// to, and `None` where its source clones none (GIT-033, GIT-038), or as its
/// `git` source names it ([`git_repo_url`], GIT-042); as it is written where a
/// `github`, `gitlab`, `gitea` or `bitbucket` source names a URL of its own
/// ([`repo_url_of`], GIT-074, GIT-075).
///
/// The owner and the repository are read as its clone reads them
/// ([`oxploy_jobs::deploy::compose_source_columns`], GIT-034).
pub(crate) fn compose_repo_url(
    compose: &oxploy_infra::db::entities::compose::Model,
    hosts: &SourceHosts,
) -> Option<String> {
    let columns = oxploy_jobs::deploy::compose_source_columns(compose);
    repo_url_of(
        hosts,
        compose.into(),
        columns.owner,
        columns.repository,
        compose.custom_git_url.as_deref(),
    )
}

/// [`git_repo_url`] for a `git` source. For a `github`, `gitlab`, `gitea` or
/// `bitbucket` source, the repository where it is a URL of its own
/// ([`oxploy_jobs::deploy::is_own_url`]), as it is written and as its clone
/// goes to it (`build_git_url` and `build_compose_git_url`, GIT-071, GIT-072),
/// and else [`repo_url_on`] the host the links of `source` stand on
/// ([`SourceHosts::pages_of`]).
fn repo_url_of(
    hosts: &SourceHosts,
    source: RepositorySource<'_>,
    owner: Option<&str>,
    repository: Option<&str>,
    custom_git_url: Option<&str>,
) -> Option<String> {
    match source {
        RepositorySource::Git => git_repo_url(custom_git_url, repository),
        RepositorySource::Github(_)
        | RepositorySource::Gitlab(_)
        | RepositorySource::Gitea(_)
        | RepositorySource::Bitbucket => repository
            .filter(|repository| oxploy_jobs::deploy::is_own_url(repository))
            .map(str::to_owned)
            .or_else(|| {
                hosts.pages_of(source).and_then(|pages| repo_url_on(pages, owner, repository))
            }),
        RepositorySource::Azure(_) => repository
            .filter(|repository| oxploy_jobs::deploy::is_own_url(repository))
            .map(str::to_owned)
            .or_else(|| {
                let pages = hosts.pages_of(source)?;
                Some(oxploy_providers::azure::clone_url(pages, owner?, repository?))
            }),
        RepositorySource::NoRepository => None,
    }
}

/// The address of the repository a `git` source names (GIT-042): the URL it
/// holds in `custom_git_url` where that is not empty, and else the URL its
/// shared `repository` holds where it is one of its own
/// ([`oxploy_jobs::deploy::is_own_url`]), the two as the clone of a `git`
/// application reads them (`apply_custom_git` and `build_git_url`), and `None`
/// where neither names one. No link is built of the shared `owner` and
/// `repository`.
pub(crate) fn git_repo_url(
    custom_git_url: Option<&str>,
    repository: Option<&str>,
) -> Option<String> {
    custom_git_url
        .filter(|url| !url.is_empty())
        .or_else(|| repository.filter(|url| oxploy_jobs::deploy::is_own_url(url)))
        .map(str::to_owned)
}

/// The address of the repository an application or a compose names as
/// `owner/repository` on the pages `pages` of its host (GIT-033), and `None`
/// where either is not named.
pub(crate) fn repo_url_on(
    pages: &str,
    owner: Option<&str>,
    repository: Option<&str>,
) -> Option<String> {
    match (owner, repository) {
        (Some(owner), Some(repository)) => Some(format!("{pages}/{owner}/{repository}")),
        _ => None,
    }
}

/// The private key of a GitHub account, read back under the data key.
///
/// The manifest flow stores it encrypted (`enc:` and the ciphertext); an
/// account written before it holds it in the clear, which reads back as it
/// is.
pub(crate) fn private_key_of(
    key: Option<&Vec<u8>>,
    account: &github::Model,
) -> Result<Option<String>, ApiError> {
    let Some(stored) = account.github_private_key.as_deref() else {
        return Ok(None);
    };
    crate::crypto::decrypt_value(key, stored).map(Some).map_err(|e| {
        tracing::warn!(github_id = %account.github_id, error = %e, "the GitHub App private key of an account cannot be read");
        ApiError::Upstream(format!("the GitHub App private key cannot be read: {e}"))
    })
}

/// The client of a GitHub account's App installation.
///
/// It acts as the App on the repositories the installation can reach, and
/// asks the API `github_url` names: GitHub's own when that is empty or names
/// the pages of GitHub, as on GitHub Enterprise the one it names (P10.S07).
/// `key` is the data key the private key is stored under.
pub(crate) fn installation_client(
    key: Option<&Vec<u8>>,
    account: &github::Model,
) -> Result<oxploy_providers::GitHubClient, ApiError> {
    let unusable = |reason: String| {
        ApiError::Upstream(format!("the GitHub App credentials cannot be used: {reason}"))
    };
    let (Some(app_id), Some(installation)) =
        (account.github_app_id, account.github_installation_id.as_deref())
    else {
        return Err(ApiError::BadRequest(
            "the GitHub provider has no GitHub App configured: it needs an App id, a private key and an installation id".to_owned(),
        ));
    };
    let installation = installation
        .parse::<u64>()
        .map_err(|_| unusable("the installation id is not a number".to_owned()))?;
    let Some(key) = private_key_of(key, account)? else {
        return Err(ApiError::BadRequest(
            "the GitHub provider has no GitHub App configured: it needs an App id, a private key and an installation id".to_owned(),
        ));
    };
    let api_base = oxploy_providers::github_app::api_base_of(&account.github_url);
    let app = oxploy_providers::GitHubClient::new_app_on(i64::from(app_id), &key, api_base)
        .map_err(|e| unusable(e.to_string()))?;
    app.installation(installation)
        .map_err(|e| unusable(format!("GitHub gave no client for the installation: {e}")))
}

/// Query parameters for listing the branches of a GitHub repository.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListGithubBranchesParams {
    /// Repository in `owner/repo` form.
    pub repo: String,
}

/// A GitHub branch item.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GithubBranchItem {
    /// Branch name.
    pub name: String,
    /// SHA of the tip commit.
    pub commit_sha: String,
}

/// The branches of a GitHub repository.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GithubBranchesResponse {
    /// The branches of the repository.
    pub branches: Vec<GithubBranchItem>,
    /// How many branches the repository has.
    pub total: usize,
    /// The GitHub provider the branches were read through.
    pub provider_id: String,
    /// The repository, in `owner/repo` form.
    pub repo: String,
}

/// Split `owner/repo` into the two path segments GitHub is asked for.
///
/// Each may hold letters, digits, `.`, `-` and `_` and nothing else, because
/// the client puts them into the request's path as they are.
pub(crate) fn split_repo(repo: &str) -> Result<(&str, &str), ApiError> {
    let bad = || {
        ApiError::BadRequest(
            "repo must be an owner and a repository name, as owner/repo".to_owned(),
        )
    };
    let (owner, name) = repo.split_once('/').ok_or_else(bad)?;
    let plain = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    if plain(owner) && plain(name) { Ok((owner, name)) } else { Err(bad()) }
}

/// List the branches of a GitHub repository (GIT-004).
///
/// The branches are read through a provider's GitHub App installation.
/// `{id}` is the git provider, as for the other three hosts, and the caller
/// may ask only for a provider they may use: one they made, or one shared
/// with their organization.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/{id}/branches",
    operation_id = "github_list_branches",
    tag = "github",
    params(("id" = String, Path), ListGithubBranchesParams),
    responses((status = OK, body = GithubBranchesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGithubBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<GithubBranchesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = git_provider::provider_for_use(&state.db, &auth, &provider_id).await?;
    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
    {
        return Err(ApiError::BadRequest("Provider is not a GitHub provider".to_owned()));
    }
    let (owner, repo) = split_repo(&params.repo)?;
    let Some(account) = account_of(&state.db, &provider.git_provider_id).await? else {
        return Err(ApiError::NotFound(
            "GitHub App configuration not found for this provider".to_owned(),
        ));
    };
    let client = installation_client(state.encryption_key.as_deref(), &account)?;

    let branches = client.list_branches(owner, repo).await.map_err(|e| {
        tracing::warn!(provider = %provider.git_provider_id, error = %e, "GitHub branch listing failed");
        ApiError::Upstream(format!("GitHub listed no branches of {}: {e}", params.repo))
    })?;
    let items: Vec<GithubBranchItem> = branches
        .into_iter()
        .map(|b| GithubBranchItem { name: b.name, commit_sha: b.commit_sha })
        .collect();
    let total = items.len();

    Ok(Json(GithubBranchesResponse { branches: items, total, provider_id, repo: params.repo }))
}

/// Read a file of a GitHub repository (GIT-020).
///
/// `GET /github/{id}/file?repo=owner/repo&path=docker-compose.yml&branch=main`:
/// the file is read through the provider's GitHub App installation, at
/// `branch` or else at the default branch of the repository. A file that is
/// not there is `404`; the caller may ask only for a provider they may use,
/// as for [`list_branches`].
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/github/{id}/file",
    operation_id = "github_read_file",
    tag = "github",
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
        oxploy_infra::db::entities::enums::GitProviderType::Github,
        "GitHub",
    )
    .await?;
    super::repository_file::read(&state, &provider, &params).await.map(Json)
}

/// Test a GitHub provider (GIT-005).
///
/// GitHub is asked, as the provider's App installation, for the repositories
/// the installation may read. A GitHub App has no token that expires, so
/// what fails here is a private key, an App id or an installation that
/// GitHub no longer knows. The permissions the installation was given are
/// not read by this: metadata is enough to list repositories.
pub(crate) async fn test_connection(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<GitProviderTestResponse, ApiError> {
    let configured = |account: &github::Model| {
        account.github_app_id.is_some()
            && account.github_private_key.is_some()
            && account.github_installation_id.is_some()
    };
    let Some(account) = account_of(&state.db, &provider.git_provider_id).await? else {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider has no GitHub account",
        ));
    };
    if !configured(&account) {
        return Ok(GitProviderTestResponse::not_configured(
            provider,
            "The provider's GitHub account has no complete GitHub App: it needs an App id, a private key and an installation id",
        ));
    }
    let client = match installation_client(state.encryption_key.as_deref(), &account) {
        Ok(client) => client,
        Err(error) => {
            return Ok(GitProviderTestResponse::not_configured(provider, &detail_of(&error)));
        }
    };
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Refresh a GitHub installation token.
///
/// Refreshing needs the OAuth flow against GitHub's API, and the provider
/// sub-tables (refresh_token, access_token, …) are not wired to the
/// git_provider entity yet (P10). Answering `acknowledged` while refreshing
/// nothing would be a fake success, so this says `501` until then.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/github/refresh-token",
    operation_id = "github_refresh_github_token",
    tag = "github",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_github_token(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    Err(ApiError::NotImplemented(
        "GitHub token refresh is not implemented: the OAuth refresh flow lands with the provider work (P10)".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // GithubProviderResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_provider_response_serialize() {
        let resp = GithubProviderResponse {
            id: "prov_abc123".to_string(),
            name: "my-github".to_string(),
            provider_type: "github".to_string(),
            created_at: "2025-01-15T10:30:00Z".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubProviderResponse");
        assert_eq!(val["id"], "prov_abc123");
        assert_eq!(val["name"], "my-github");
        assert_eq!(val["provider_type"], "github");
        assert_eq!(val["created_at"], "2025-01-15T10:30:00Z");
    }

    #[test]
    fn github_provider_response_serialize_empty_fields() {
        let resp = GithubProviderResponse {
            id: String::new(),
            name: String::new(),
            provider_type: String::new(),
            created_at: String::new(),
        };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubProviderResponse");
        assert_eq!(val["id"], "");
        assert_eq!(val["name"], "");
        assert_eq!(val["provider_type"], "");
        assert_eq!(val["created_at"], "");
    }

    // -----------------------------------------------------------------------
    // GithubWebhookRequest (Deserialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_webhook_request_deserialize_push() {
        let json = r#"{
            "event": "push",
            "payload": {
                "repository": {
                    "full_name": "octocat/hello-world"
                },
                "ref": "refs/heads/main"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize GithubWebhookRequest");
        assert_eq!(req.event, "push");
        assert_eq!(req.payload["repository"]["full_name"], "octocat/hello-world");
        assert_eq!(req.payload["ref"], "refs/heads/main");
    }

    #[test]
    fn github_webhook_request_deserialize_ping() {
        let json = r#"{
            "event": "ping",
            "payload": {
                "zen": "Keep it simple"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize ping GithubWebhookRequest");
        assert_eq!(req.event, "ping");
        assert_eq!(req.payload["zen"], "Keep it simple");
    }

    #[test]
    fn github_webhook_request_deserialize_empty_payload() {
        let json = r#"{
            "event": "delete",
            "payload": {}
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize empty-payload GithubWebhookRequest");
        assert_eq!(req.event, "delete");
        assert!(req.payload.as_object().expect("payload is object").is_empty());
    }

    fn github_account_model(url: &str) -> github::Model {
        github::Model {
            github_id: "gh-test".to_owned(),
            github_app_name: None,
            github_app_id: None,
            github_client_id: None,
            github_client_secret: None,
            github_installation_id: None,
            github_private_key: None,
            github_webhook_secret: None,
            git_provider_id: "gp-test".to_owned(),
            github_url: url.to_owned(),
            github_app_permissions: None,
            github_app_events: None,
            github_missing_permissions: None,
            github_permissions_synced_at: None,
            github_permissions_sync_error: None,
        }
    }

    #[test]
    fn on_github_itself_only_for_githubs_own_api() {
        // PRV-023: the production ask predicate is this function, so it
        // alone decides which accounts a github.com pull request is
        // asked through in turn.
        assert!(on_github_itself(&github_account_model("https://github.com")));
        assert!(on_github_itself(&github_account_model("")));
        assert!(on_github_itself(&github_account_model("https://api.github.com")));
        assert!(!on_github_itself(&github_account_model("https://ghe.example.com")));
        assert!(!on_github_itself(&github_account_model("http://127.0.0.1:4321")));
    }

    async fn insert_turn_account(
        db: &sea_orm::DatabaseConnection,
        provider_id: &str,
        account_id: &str,
        installation: &str,
        url: String,
        org: &str,
        user: &str,
    ) {
        use sea_orm::{ActiveModelTrait as _, Set};
        oxploy_infra::db::entities::git_provider::ActiveModel {
            git_provider_id: Set(provider_id.to_owned()),
            name: Set(provider_id.to_owned()),
            provider_type: Set(oxploy_infra::db::entities::enums::GitProviderType::Github),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            organization_id: Set(org.to_owned()),
            user_id: Set(user.to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(db)
        .await
        .unwrap();
        oxploy_infra::db::entities::github::ActiveModel {
            github_id: Set(account_id.to_owned()),
            github_app_name: Set(None),
            github_app_id: Set(Some(4242)),
            github_client_id: Set(None),
            github_client_secret: Set(None),
            github_installation_id: Set(Some(installation.to_owned())),
            github_private_key: Set(Some(oxploy_test_support::fixtures::TEST_RSA_PEM.to_owned())),
            github_webhook_secret: Set(None),
            git_provider_id: Set(provider_id.to_owned()),
            github_url: Set(url),
            github_app_permissions: Set(None),
            github_app_events: Set(None),
            github_missing_permissions: Set(None),
            github_permissions_synced_at: Set(None),
            github_permissions_sync_error: Set(None),
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// PRV-023: asked in turn, a pull request goes to the account whose
    /// installation answers it (the first account asked 404s), and to
    /// none where every account asked does, or none may be asked.
    #[tokio::test]
    async fn pull_request_in_turn_asks_until_one_answers() {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_test_support::fixtures::{FakeGitHub, FakeGitHubRoute};
        let state = AppState::new_test(oxploy_test_support::db::create_test_db_core().await);
        oxploy_test_support::fixtures::seed_user_org(&state.db, "user-turn", "org-turn")
            .await
            .unwrap();
        let head_sha = "a".repeat(40);
        let pr_body = format!(
            "{{\"number\":7,\"title\":\"Feat\",\"html_url\":\"https://github.com/acme/api/pull/7\",\"state\":\"open\",\"base\":{{\"ref\":\"main\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"acme/api\",\"id\":111,\"fork\":false}}}},\"head\":{{\"ref\":\"feat-x\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"acme/api\",\"id\":111,\"fork\":false}}}},\"user\":{{\"login\":\"dev\"}}}}",
            "b".repeat(40),
            head_sha
        );
        let mint = FakeGitHubRoute {
            method: "POST",
            contains: "/access_tokens",
            status: 201,
            body: "{\"token\":\"fake-token\"}",
        };
        let fake_a = FakeGitHub::start(vec![
            mint.clone(),
            FakeGitHubRoute {
                method: "GET",
                contains: "/pulls/7",
                status: 404,
                body: "{\"message\":\"Not Found\"}",
            },
        ])
        .await;
        let fake_b = FakeGitHub::start(vec![
            mint,
            FakeGitHubRoute {
                method: "GET",
                contains: "/pulls/7",
                status: 200,
                body: Box::leak(pr_body.clone().into_boxed_str()),
            },
        ])
        .await;
        insert_turn_account(
            &state.db,
            "gp-turn-a",
            "gh-turn-a",
            "111",
            fake_a.base_url(),
            "org-turn",
            "user-turn",
        )
        .await;
        insert_turn_account(
            &state.db,
            "gp-turn-b",
            "gh-turn-b",
            "222",
            fake_b.base_url(),
            "org-turn",
            "user-turn",
        )
        .await;

        let (pr, account) = pull_request_in_turn(&state, |_| false, &|_| true, "acme", "api", 7)
            .await
            .unwrap_or_else(|_| panic!("a pull request was answered"));
        assert_eq!(account.github_id, "gh-turn-b");
        assert_eq!(pr.head_sha.as_deref(), Some(head_sha.as_str()));
        assert!(fake_a.seen().await.contains("/pulls/7"), "the first account was asked first");
        assert!(fake_b.seen().await.contains("/pulls/7"), "the second account was asked next");

        // Where the predicate admits no account, none is asked and the
        // pull request is unknown: the production predicate admits only
        // accounts on GitHub itself (on_github_itself, tested above).
        let none_asked =
            pull_request_in_turn(&state, |_| false, &|_| false, "acme", "api", 7).await;
        assert!(matches!(&none_asked, Err(NoAnswer::Unaskable(why)) if why.contains("github.com")));
    }
}
