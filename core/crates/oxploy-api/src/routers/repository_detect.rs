//! What a git URL is: a public repository and its default branch (GIT-015).
//!
//! `git ls-remote --symref <url> HEAD` is asked first, with no credential: a
//! repository that answers is public, and the ref `HEAD` points at is its
//! default branch. One that refuses is read through a connected provider
//! when the request names one, as the provider's own API says of it.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_providers::ProviderError;
use serde::Deserialize;
use std::time::Duration;
use tracing::instrument;

/// How long `git ls-remote` may take.
const LS_REMOTE_TIMEOUT: Duration = Duration::from_secs(20);

/// The longest URL read.
const MAX_URL_LEN: usize = 2048;

/// Query of `GET /repositories/detect`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DetectRepositoryParams {
    /// The `http` or `https` URL of a git repository, written without a user
    /// or a password.
    pub url: String,
    /// A git provider the caller may use, asked for the repository when it
    /// is not public and stands on the provider's own instance.
    pub provider_id: Option<String>,
}

/// What `GET /repositories/detect` answers.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DetectedRepository {
    /// The URL read.
    pub url: String,
    /// Whether the repository is public. `true` when it was read with no
    /// credential; `false` when only a provider's credentials read it;
    /// absent when nothing could say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public: Option<bool>,
    /// The branch `HEAD` points at, where it was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    /// The commit `HEAD` names, when it was read with no credential.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    /// `git` when `git ls-remote` read the repository, `provider` when a
    /// connected provider's API did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    /// The provider asked, where one was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// Why `git ls-remote` did not read the repository, where a provider
    /// read it instead, or why nothing could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What `HEAD` of a repository points at, as `git ls-remote --symref` says.
#[derive(Debug, Default)]
struct RemoteHead {
    /// The branch `HEAD` points at, where it points at a branch.
    branch: Option<String>,
    /// The commit `HEAD` names.
    sha: Option<String>,
}

/// The URL as `git ls-remote` is given it.
///
/// # Errors
///
/// [`ApiError::Validation`] for anything but an `http` or `https` URL with a
/// host, written without a user or a password: the URL is given to a process
/// as an argument, where another user of the host could read it.
fn ls_remote_url(raw: &str) -> Result<url::Url, ApiError> {
    let invalid = |why: &str| ApiError::Validation {
        fields: [("url".to_owned(), vec![why.to_owned()])].into(),
    };
    let raw = raw.trim();
    if raw.len() > MAX_URL_LEN {
        return Err(invalid("the URL is longer than 2048 characters"));
    }
    let url = url::Url::parse(raw).map_err(|_| invalid("the URL cannot be read"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(invalid("the URL must be an http or https URL of a git repository"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "write the URL without a user or a password: a public repository needs none, and a \
             private one is read through a connected provider",
        ));
    }
    Ok(url)
}

/// `git ls-remote --symref <url> HEAD`, with no credential of this host's
/// user: no credential helper, no system or global configuration and no
/// prompt.
///
/// # Errors
///
/// Why the repository was not read, in the words of git where it said why.
async fn ls_remote_head(url: &url::Url) -> Result<RemoteHead, String> {
    use std::process::Stdio;
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-c")
        .arg("credential.helper=")
        .args(["ls-remote", "--symref"])
        .arg(url.as_str())
        .arg("HEAD")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(LS_REMOTE_TIMEOUT, command.output()).await;
    let output = match output {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(format!("git did not start: {error}")),
        Err(_) => return Err("git ls-remote did not answer within 20 seconds".to_owned()),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("git ls-remote could not read the repository")
            .chars()
            .take(300)
            .collect());
    }
    Ok(remote_head(&String::from_utf8_lossy(&output.stdout)))
}

/// The branch and the commit `HEAD` names, from the answer of
/// `git ls-remote --symref`: a `ref: refs/heads/<branch>\tHEAD` line and a
/// `<sha>\tHEAD` line.
fn remote_head(stdout: &str) -> RemoteHead {
    let mut head = RemoteHead::default();
    for line in stdout.lines() {
        if let Some(target) = line.strip_prefix("ref: ") {
            head.branch = target
                .split('\t')
                .next()
                .and_then(|target| target.strip_prefix("refs/heads/"))
                .map(str::to_owned);
        } else if let Some((sha, "HEAD")) = line.split_once('\t') {
            head.sha = Some(sha.trim().to_owned());
        }
    }
    head
}

/// The path of a git URL after its host, without a leading or a trailing
/// slash and without `.git`: the full path of a repository on its host, as
/// GitLab names a project of nested groups.
fn full_path(url: &url::Url) -> String {
    let path = url.path().trim_matches('/');
    path.strip_suffix(".git").unwrap_or(path).to_owned()
}

/// The owner and the repository a git URL names: the last two segments of
/// its path. GitLab is asked for the whole path instead ([`full_path`]).
///
/// # Errors
///
/// [`ApiError::Validation`] when the path names no owner and repository.
fn repository_path(url: &url::Url) -> Result<(String, String), ApiError> {
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut segments = path.rsplit('/');
    let repository = segments.next().unwrap_or_default();
    let owner = segments.next().unwrap_or_default();
    if owner.is_empty() || repository.is_empty() {
        return Err(ApiError::Validation {
            fields: [(
                "url".to_owned(),
                vec!["the URL path must end with an owner and a repository".to_owned()],
            )]
            .into(),
        });
    }
    Ok((owner.to_owned(), repository.to_owned()))
}

/// Whether two URLs stand on the same host and port.
fn same_host(a: &str, b: &url::Url) -> bool {
    url::Url::parse(a.trim()).is_ok_and(|a| {
        a.host_str()
            .is_some_and(|host| b.host_str().is_some_and(|other| host.eq_ignore_ascii_case(other)))
            && a.port_or_known_default() == b.port_or_known_default()
    })
}

/// What a connected provider says of a repository on its own instance.
#[derive(Debug)]
struct ProviderRepository {
    /// Whether the repository is public there.
    public: bool,
    /// Its default branch.
    default_branch: String,
}

/// Ask the provider `provider_id` for the repository `url` names, through
/// the credentials the caller may use (GIT-006).
///
/// The URL must stand on the provider's own instance: the answer is `400`
/// otherwise, since the provider's API knows nothing of another host.
///
/// # Errors
///
/// [`ApiError::NotFound`] where the provider knows no such repository,
/// [`ApiError::BadRequest`] where its account is not configured, and what
/// the account's token, a `git` source or a branch listing of it answers.
async fn through_provider(
    state: &AppState,
    auth: &AuthUser,
    provider_id: &str,
    url: &url::Url,
) -> Result<ProviderRepository, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let provider = git_provider::provider_for_use(&state.db, auth, provider_id).await?;
    let (owner, repository) = repository_path(url)?;
    let elsewhere = |host: &str| {
        ApiError::BadRequest(format!(
            "the URL stands on {}, not on the {host} instance of this provider, whose API is \
             asked for it",
            url.host_str().unwrap_or("no host")
        ))
    };
    let repository = match provider.provider_type {
        GitProviderType::Github => {
            let account =
                super::github::account_of(&state.db, &provider.git_provider_id).await?.ok_or_else(
                    || ApiError::BadRequest("the provider has no GitHub account".to_owned()),
                )?;
            let own = oxploy_providers::github_app::api_base_of(&account.github_url)
                == oxploy_providers::github_app::GITHUB_API_BASE;
            if own && !url.host_str().is_some_and(|host| host.eq_ignore_ascii_case("github.com")) {
                return Err(elsewhere("github.com"));
            }
            if !own && !same_host(&account.github_url, url) {
                return Err(elsewhere("GitHub Enterprise"));
            }
            let client =
                super::github::installation_client(state.encryption_key.as_deref(), &account)?;
            let repo = client
                .get_repo(&owner, &repository)
                .await
                .map_err(|e| not_found(e, &owner, &repository))?;
            ProviderRepository { public: !repo.private, default_branch: repo.default_branch }
        }
        GitProviderType::Gitlab => {
            let account = oxploy_infra::db::entities::gitlab::Entity::find()
                .filter(
                    oxploy_infra::db::entities::gitlab::Column::GitProviderId
                        .eq(&provider.git_provider_id),
                )
                .one(&state.db)
                .await?
                .ok_or_else(|| {
                    ApiError::BadRequest("the provider has no GitLab account".to_owned())
                })?;
            if !same_host(&account.gitlab_url, url) {
                return Err(elsewhere("GitLab"));
            }
            let token = git_provider::usable_token(
                &state.db,
                git_provider::data_key(state),
                oxploy_jobs::git_token::TokenHost::Gitlab,
                &account.gitlab_id,
            )
            .await?;
            let repo = oxploy_providers::gitlab::GitLabClient::new(&account.gitlab_url, &token)
                .get_repo(&full_path(url))
                .await
                .map_err(|e| not_found(e, &owner, &repository))?;
            ProviderRepository {
                public: repo.visibility.eq_ignore_ascii_case("public"),
                default_branch: repo.default_branch,
            }
        }
        GitProviderType::Gitea => {
            let account = oxploy_infra::db::entities::gitea::Entity::find()
                .filter(
                    oxploy_infra::db::entities::gitea::Column::GitProviderId
                        .eq(&provider.git_provider_id),
                )
                .one(&state.db)
                .await?
                .ok_or_else(|| {
                    ApiError::BadRequest("the provider has no Gitea account".to_owned())
                })?;
            if !same_host(&account.gitea_url, url) {
                return Err(elsewhere("Gitea"));
            }
            let token = git_provider::usable_token(
                &state.db,
                git_provider::data_key(state),
                oxploy_jobs::git_token::TokenHost::Gitea,
                &account.gitea_id,
            )
            .await?;
            let repo = oxploy_providers::gitea::GiteaClient::new(&account.gitea_url, &token)
                .get_repo(&owner, &repository)
                .await
                .map_err(|e| not_found(e, &owner, &repository))?;
            ProviderRepository { public: !repo.private, default_branch: repo.default_branch }
        }
        GitProviderType::Bitbucket => {
            let account = oxploy_infra::db::entities::bitbucket::Entity::find()
                .filter(
                    oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                        .eq(&provider.git_provider_id),
                )
                .one(&state.db)
                .await?
                .ok_or_else(|| {
                    ApiError::BadRequest("the provider has no Bitbucket account".to_owned())
                })?;
            if !url.host_str().is_some_and(|host| host.eq_ignore_ascii_case("bitbucket.org")) {
                return Err(elsewhere("bitbucket.org"));
            }
            // The API token and the app password are read back under the data
            // key (P10.S06).
            let client = super::git_provider_account::bitbucket_credentials(
                state.encryption_key.as_deref(),
                &account,
            )?
            .client()
            .ok_or_else(|| {
                ApiError::BadRequest(
                    "the provider's Bitbucket account has neither an API token nor a \
                             username with an app password"
                        .to_owned(),
                )
            })?;
            let repo = client
                .get_repo(&format!("{owner}/{repository}"))
                .await
                .map_err(|e| not_found(e, &owner, &repository))?;
            ProviderRepository { public: !repo.private, default_branch: repo.main_branch }
        }
        GitProviderType::Azure => {
            let account = super::azure::account_of(state, &provider).await?;
            let under = oxploy_providers::azure::repository_key(&account.organization_url);
            let named = oxploy_providers::azure::repository_key(url.as_str());
            let (project, name) = under
                .zip(named)
                .and_then(|(under, named)| {
                    let rest = named.strip_prefix(&format!("{under}/"))?;
                    let (project, name) = rest.split_once("/_git/")?;
                    Some((project.to_owned(), name.to_owned()))
                })
                .ok_or_else(|| elsewhere("the organization of the Azure DevOps account"))?;
            let found = super::azure::client_of(state, &account)?
                .get_repository(&project, &name)
                .await
                .map_err(|e| not_found(e, &project, &name))?;
            ProviderRepository {
                public: false,
                default_branch: found.default_branch.unwrap_or_else(|| "main".to_owned()),
            }
        }
    };
    Ok(repository)
}

/// `GET /repositories/detect`: whether a git URL is a public repository and
/// what its default branch is (GIT-015).
///
/// `git ls-remote --symref <url> HEAD` is asked first, with no credential.
/// A repository that answers is public, and the branch its `HEAD` points at
/// is answered. One that refuses is asked of `provider_id` where the request
/// names one: the provider's API is read with the credentials the caller may
/// use, and answers whether the repository is public there and its default
/// branch. Where nothing could read it, `public` and `default_branch` are
/// absent and `reason` says why.
#[instrument(skip_all, fields(url = %params.url))]
#[utoipa::path(
    get,
    path = "/repositories/detect",
    operation_id = "repository_detect_detect_repository",
    tag = "repository_detect",
    params(DetectRepositoryParams),
    responses((status = OK, body = DetectedRepository)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn detect_repository(
    auth: AuthUser,
    Query(params): Query<DetectRepositoryParams>,
    State(state): State<AppState>,
) -> Result<Json<DetectedRepository>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let url = ls_remote_url(&params.url)?;
    let answer = DetectedRepository {
        url: url.as_str().to_owned(),
        public: None,
        default_branch: None,
        head_sha: None,
        source: None,
        provider_id: params.provider_id.clone(),
        reason: None,
    };
    let refused = match ls_remote_head(&url).await {
        Ok(head) => {
            return Ok(Json(DetectedRepository {
                public: Some(true),
                default_branch: head.branch,
                head_sha: head.sha,
                source: Some("git"),
                reason: None,
                ..answer
            }));
        }
        Err(reason) => reason,
    };
    let Some(provider_id) = params.provider_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(Json(DetectedRepository { reason: Some(refused), ..answer }));
    };
    let repository = through_provider(&state, &auth, provider_id, &url).await?;
    Ok(Json(DetectedRepository {
        public: Some(repository.public),
        default_branch: Some(repository.default_branch),
        source: Some("provider"),
        reason: Some(refused),
        ..answer
    }))
}

/// A provider that knows no such repository answers `404`, so that the
/// caller can tell it from one that could not be asked.
fn not_found(error: ProviderError, owner: &str, repository: &str) -> ApiError {
    match error {
        ProviderError::NotFound { .. } => ApiError::NotFound(format!(
            "the provider knows no repository {owner}/{repository} its credentials may read"
        )),
        error => {
            ApiError::Upstream(format!("the provider could not read {owner}/{repository}: {error}"))
        }
    }
}
