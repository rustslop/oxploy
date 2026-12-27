//! Reading a file of a repository through a git provider (GIT-020).
//!
//! A form that sets a deployment up from a repository asks for a file of it,
//! to find out what the repository holds: a compose file, an `.env.example`
//! or a Dockerfile. The four `GET /{host}/{id}/file` routes come here.

use oxploy_infra::db::entities::bitbucket;
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_infra::db::entities::gitea;
use oxploy_infra::db::entities::gitlab;
use oxploy_jobs::git_token::TokenHost;
use oxploy_providers::ProviderError;
use oxploy_providers::file::RepositoryFile;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider::{self, data_key, usable_token};
use crate::routers::git_provider_account::bitbucket_credentials;
use crate::routers::github;
use crate::state::AppState;

/// The query of `GET /{host}/{id}/file`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadFileParams {
    /// The repository: `owner/repo` for GitHub, Gitea and Bitbucket, and the
    /// path with its namespace for GitLab, as `group/project`.
    pub repo: String,
    /// The path of the file in the repository.
    pub path: String,
    /// The branch to read the file at. With none, the default branch of the
    /// repository is read.
    pub branch: Option<String>,
}

/// The answer of `GET /{host}/{id}/file`.
#[derive(Debug, Serialize)]
pub struct RepositoryFileResponse {
    /// The git provider the file was read through.
    pub provider_id: String,
    /// The repository, as it was asked for.
    pub repo: String,
    /// The branch the file was read at: the one asked for, or the default
    /// branch of the repository.
    pub branch: String,
    /// The path of the file.
    pub path: String,
    /// The content of the file.
    pub content: String,
}

/// The git provider of a `file` route: one the caller may use, and one of
/// the host the route is for.
pub(crate) async fn provider_of(
    state: &AppState,
    auth: &AuthUser,
    provider_id: &str,
    host: GitProviderType,
    host_name: &str,
) -> Result<GitProviderModel, ApiError> {
    let provider = git_provider::provider_for_use(&state.db, auth, provider_id).await?;
    if provider.provider_type != host {
        return Err(ApiError::BadRequest(format!("Provider is not a {host_name} provider")));
    }
    Ok(provider)
}

/// Read a file of a repository through `provider`, whichever host it is
/// with (GIT-020).
///
/// The file is read at `branch`, or else at the default branch of the
/// repository. A file that is not there, or a path that is a directory, is
/// `404`; one larger than [`oxploy_providers::file::MAX_FILE_BYTES`] is
/// `413`, and one that is not text is `422`.
#[instrument(skip_all)]
pub(crate) async fn read(
    state: &AppState,
    provider: &GitProviderModel,
    params: &ReadFileParams,
) -> Result<RepositoryFileResponse, ApiError> {
    let host = match provider.provider_type {
        GitProviderType::Github => "GitHub",
        GitProviderType::Gitlab => "GitLab",
        GitProviderType::Gitea => "Gitea",
        GitProviderType::Bitbucket => "Bitbucket",
        GitProviderType::Azure => "Azure DevOps",
    };
    let segments = if provider.provider_type == GitProviderType::Azure {
        let (project, repository) = super::azure::project_and_repository(&params.repo)?;
        vec![project, repository]
    } else {
        repository_of(host, &params.repo)?
    };
    let path = checked_path(&params.path)?;
    let branch = match params.branch.as_deref().filter(|branch| !branch.is_empty()) {
        Some(branch) => Some(checked_branch(branch)?),
        None => None,
    };
    let (branch, file) = match provider.provider_type {
        GitProviderType::Github => {
            through_github(state, provider, segments[0], segments[1], path, branch).await
        }
        GitProviderType::Gitlab => {
            through_gitlab(state, provider, &params.repo, path, branch).await
        }
        GitProviderType::Gitea => {
            through_gitea(state, provider, segments[0], segments[1], path, branch).await
        }
        GitProviderType::Bitbucket => {
            through_bitbucket(state, provider, segments[0], segments[1], path, branch).await
        }
        GitProviderType::Azure => {
            through_azure(state, provider, segments[0], segments[1], path, branch).await
        }
    }?;
    Ok(RepositoryFileResponse {
        provider_id: provider.git_provider_id.clone(),
        repo: params.repo.clone(),
        branch,
        path: file.path,
        content: file.content,
    })
}

/// The owner and the repository, or the path of a GitLab project with its
/// namespace, out of `repository`: the `repo` of the `file` routes and of the
/// `branches` routes of GitLab, Gitea and Bitbucket (GIT-027).
///
/// Each segment may hold letters, digits, `.`, `-` and `_` and nothing else,
/// because each goes into the path of a request as it is. GitLab nests a
/// project under its groups; the other hosts name an owner and a repository,
/// so they give exactly two segments.
pub(super) fn repository_of<'a>(host: &str, repository: &'a str) -> Result<Vec<&'a str>, ApiError> {
    let bad = || {
        ApiError::BadRequest(
            match host {
                "GitLab" => {
                    "repo must be the path of a project with its namespace, as group/project"
                }
                _ => "repo must be an owner and a repository name, as owner/repo",
            }
            .to_owned(),
        )
    };
    let plain = |segment: &str| {
        !segment.is_empty()
            && segment.len() <= 100
            && segment.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    let segments: Vec<&str> = repository.split('/').collect();
    if segments.len() < 2 || segments.iter().any(|segment| !plain(segment)) {
        return Err(bad());
    }
    if host != "GitLab" && segments.len() != 2 {
        return Err(bad());
    }
    Ok(segments)
}

/// A path in a repository: relative, with no `.`, `..` or empty segment and
/// no control character, since each segment goes into a request.
fn checked_path(path: &str) -> Result<&str, ApiError> {
    let plain = path.len() <= 1024
        && !path.chars().any(char::is_control)
        && path.split('/').all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if !plain {
        return Err(ApiError::BadRequest(
            "path must be a file path in the repository: relative, with no '.', '..' or empty \
             segment"
                .to_owned(),
        ));
    }
    Ok(path)
}

/// A branch, tag or commit a host takes as a reference, which goes encoded
/// into a request.
fn checked_branch(branch: &str) -> Result<&str, ApiError> {
    let plain = branch.len() <= 255
        && !branch.starts_with('-')
        && !branch.chars().any(|c| c.is_control() || c.is_whitespace());
    if !plain {
        return Err(ApiError::BadRequest(
            "branch must be a branch, a tag or a commit of the repository".to_owned(),
        ));
    }
    Ok(branch)
}

/// The default branch of a repository, of what the host said of it.
fn default_branch_of(
    host: &str,
    repository: &str,
    found: Result<String, ProviderError>,
) -> Result<String, ApiError> {
    match found {
        Ok(branch) => Ok(branch),
        Err(ProviderError::NotFound { .. }) => Err(ApiError::NotFound(format!(
            "{host} knows no repository {repository} its credentials may read"
        ))),
        Err(error) => Err(ApiError::Upstream(format!(
            "{host} could not read the repository {repository}: {error}"
        ))),
    }
}

/// How a read the host could not answer is answered to the caller.
fn refused(host: &str, error: ProviderError) -> ApiError {
    match error {
        ProviderError::NotFound { resource, .. } => {
            ApiError::NotFound(format!("{host} has no file {resource}"))
        }
        ProviderError::TooLarge { resource, .. } => {
            ApiError::PayloadTooLarge(format!("{resource}; at most 1 MiB is read"))
        }
        ProviderError::NotText { resource, .. } => ApiError::Validation {
            fields: [("path".to_owned(), vec![format!("{resource}: not a text file")])].into(),
        },
        error => {
            warn!(host, error = %error, "a file of a repository could not be read");
            ApiError::Upstream(format!("{host} could not read the file: {error}"))
        }
    }
}

/// Read through the GitHub App installation of the provider's account.
async fn through_github(
    state: &AppState,
    provider: &GitProviderModel,
    owner: &str,
    repo: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<(String, RepositoryFile), ApiError> {
    let Some(account) = github::account_of(&state.db, &provider.git_provider_id).await? else {
        return Err(ApiError::NotFound(
            "GitHub App configuration not found for this provider".to_owned(),
        ));
    };
    let client = github::installation_client(state.encryption_key.as_deref(), &account)?;
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => default_branch_of(
            "GitHub",
            &format!("{owner}/{repo}"),
            client.get_repo(owner, repo).await.map(|found| found.default_branch),
        )?,
    };
    let file =
        client.read_file(owner, repo, path, &branch).await.map_err(|e| refused("GitHub", e))?;
    Ok((branch, file))
}

/// Read through the GitLab account of the provider, with a token refreshed
/// first when it is expired or close to be (P10.S03).
async fn through_gitlab(
    state: &AppState,
    provider: &GitProviderModel,
    project: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<(String, RepositoryFile), ApiError> {
    let config = gitlab::Entity::find()
        .filter(gitlab::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound("GitLab OAuth config not found for this provider".into())
        })?;
    let token =
        usable_token(&state.db, data_key(state), TokenHost::Gitlab, &config.gitlab_id).await?;
    let client = oxploy_providers::GitLabClient::new(&config.gitlab_url, &token);
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => default_branch_of(
            "GitLab",
            project,
            client.get_repo(project).await.map(|found| found.default_branch),
        )?,
    };
    let file = client.read_file(project, path, &branch).await.map_err(|e| refused("GitLab", e))?;
    Ok((branch, file))
}

/// Read through the Gitea account of the provider, with a token refreshed
/// first when it is expired or close to be (P10.S03).
async fn through_gitea(
    state: &AppState,
    provider: &GitProviderModel,
    owner: &str,
    repo: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<(String, RepositoryFile), ApiError> {
    let config = gitea::Entity::find()
        .filter(gitea::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Gitea config not found for this provider".into()))?;
    let token =
        usable_token(&state.db, data_key(state), TokenHost::Gitea, &config.gitea_id).await?;
    let client = oxploy_providers::GiteaClient::new(&config.gitea_url, &token);
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => default_branch_of(
            "Gitea",
            &format!("{owner}/{repo}"),
            client.get_repo(owner, repo).await.map(|found| found.default_branch),
        )?,
    };
    let file =
        client.read_file(owner, repo, path, &branch).await.map_err(|e| refused("Gitea", e))?;
    Ok((branch, file))
}

async fn through_azure(
    state: &AppState,
    provider: &GitProviderModel,
    project: &str,
    repo: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<(String, RepositoryFile), ApiError> {
    let account = super::azure::account_of(state, provider).await?;
    let client = super::azure::client_of(state, &account)?;
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => default_branch_of(
            "Azure DevOps",
            &format!("{project}/{repo}"),
            client
                .get_repository(project, repo)
                .await
                .map(|found| found.default_branch.unwrap_or_else(|| "main".to_owned())),
        )?,
    };
    let file = client
        .read_file(project, repo, path, &branch)
        .await
        .map_err(|e| refused("Azure DevOps", e))?;
    Ok((branch, file))
}

/// Read through the Bitbucket account of the provider, with its API token or
/// its username with an app password.
async fn through_bitbucket(
    state: &AppState,
    provider: &GitProviderModel,
    workspace: &str,
    repo: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<(String, RepositoryFile), ApiError> {
    let config = bitbucket::Entity::find()
        .filter(bitbucket::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Bitbucket config not found for this provider".into()))?;
    // The API token and the app password are read back under the data key
    // (P10.S06).
    let client = bitbucket_credentials(state.encryption_key.as_deref(), &config)?
        .client()
        .ok_or_else(|| {
            ApiError::BadRequest(
                "the provider's Bitbucket account has neither an API token nor a username with \
                 an app password"
                    .to_owned(),
            )
        })?;
    let slug = format!("{workspace}/{repo}");
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => default_branch_of(
            "Bitbucket",
            &slug,
            client.get_repo(&slug).await.map(|found| found.main_branch),
        )?,
    };
    let file = client.read_file(&slug, path, &branch).await.map_err(|e| refused("Bitbucket", e))?;
    Ok((branch, file))
}
