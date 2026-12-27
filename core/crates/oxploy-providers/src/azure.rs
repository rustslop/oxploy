//! Azure DevOps (Services and Server) REST client and service hook payloads.
//!
//! A personal access token goes in the
//! `Authorization` header alone, never in a URL.

use base64::Engine as _;
use reqwest::header::HeaderValue;
use serde_json::Value;
use tracing::instrument;

use crate::connection::{ConnectionFailure, Refusal, refusal, transport_words};
use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::file::{MAX_FILE_BYTES, RepositoryFile};
use crate::token_refresh::percent_encode;

const PROVIDER: &str = "azure";
// why: Azure DevOps Server 2020 answers no REST API version newer than 6.0.
const API_VERSION: &str = "6.0";
const PAGE_SIZE: usize = 100;
const REF_PAGE_SIZE: usize = 1000;
const MAX_PAGES: usize = 100;
const DIFF_LIMIT: usize = 2000;

/// The user name git is given with a token. Azure DevOps reads the password alone.
pub const CLONE_TOKEN_USER: &str = "oxploy";

/// A project of an organization or collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// Project id.
    pub id: String,
    /// Project name.
    pub name: String,
}

/// A Git repository of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// Repository id.
    pub id: String,
    /// Repository name.
    pub name: String,
    /// The project it is in.
    pub project: String,
    /// Default branch, without `refs/heads/`.
    pub default_branch: Option<String>,
    /// The HTTPS address the host names for it.
    pub remote_url: String,
}

/// A branch of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// Tip commit id.
    pub commit_sha: String,
}

/// The address git clones `project/repository` of `organization_url` from.
#[must_use]
pub fn clone_url(organization_url: &str, project: &str, repository: &str) -> String {
    format!(
        "{}/{}/_git/{}",
        organization_url.trim_end_matches('/'),
        percent_encode(project),
        percent_encode(repository)
    )
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = bytes
            .get(at + 1..at + 3)
            .filter(|_| byte == b'%')
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(value) = escaped {
            decoded.push(value);
            at += 3;
        } else {
            decoded.push(byte);
            at += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// What two addresses of one Azure DevOps repository have in common.
///
/// The host and path in lower case, decoded, with no user in it, and with
/// `{organization}.visualstudio.com` read as `dev.azure.com/{organization}`.
#[must_use]
pub fn repository_key(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url.trim()).ok()?;
    let mut host = url.host_str()?.to_ascii_lowercase();
    let mut segments: Vec<String> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .map(|segment| percent_decode(segment).to_lowercase())
        .collect();
    if let Some(organization) = host.strip_suffix(".visualstudio.com").map(str::to_owned) {
        "dev.azure.com".clone_into(&mut host);
        if segments.first().is_some_and(|first| first == "defaultcollection") {
            segments.remove(0);
        }
        segments.insert(0, organization);
    }
    let port = url.port().map_or_else(String::new, |port| format!(":{port}"));
    Some(format!("{host}{port}/{}", segments.join("/")))
}

/// One branch a push moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchUpdate {
    /// Bare branch name.
    pub branch: String,
    /// The head before the push, `None` for a new branch.
    pub old_commit: Option<String>,
    /// The head after the push.
    pub new_commit: String,
    /// The message of the head commit, where the payload carries it.
    pub message: String,
}

/// What a `git.push` service hook says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    /// The repository's HTTPS address as the host names it.
    pub remote_url: String,
    /// Project name.
    pub project: String,
    /// Repository name.
    pub repository: String,
    /// The branches it moved. Tags and deleted branches are left out.
    pub updates: Vec<BranchUpdate>,
}

fn zero(commit: &str) -> bool {
    !commit.is_empty() && commit.bytes().all(|byte| byte == b'0')
}

/// Read a `git.push` payload. `None` when it does not carry the repository
/// and the ref updates, as with "Resource details to send" set below "All".
#[must_use]
pub fn parse_push(payload: &Value) -> Option<Push> {
    let resource = payload.get("resource")?;
    let repository = resource.get("repository")?;
    let commits = resource["commits"].as_array().map_or_default(Vec::as_slice);
    let message_of = |commit: &str| {
        commits
            .iter()
            .find(|c| c["commitId"].as_str() == Some(commit))
            .or_else(|| commits.first())
            .and_then(|c| c["comment"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let updates = resource
        .get("refUpdates")?
        .as_array()?
        .iter()
        .filter_map(|update| {
            let branch = update["name"].as_str()?.strip_prefix("refs/heads/")?;
            let new_commit = update["newObjectId"].as_str().filter(|id| !zero(id))?;
            Some(BranchUpdate {
                branch: branch.to_owned(),
                old_commit: update["oldObjectId"]
                    .as_str()
                    .filter(|id| !zero(id))
                    .map(str::to_owned),
                new_commit: new_commit.to_owned(),
                message: message_of(new_commit),
            })
        })
        .collect();
    Some(Push {
        remote_url: repository["remoteUrl"].as_str()?.to_owned(),
        project: repository["project"]["name"].as_str()?.to_owned(),
        repository: repository["name"].as_str()?.to_owned(),
        updates,
    })
}

/// A client of one organization or collection.
#[derive(Clone)]
pub struct AzureDevOpsClient {
    organization_url: String,
    token: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for AzureDevOpsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureDevOpsClient")
            .field("organization_url", &self.organization_url)
            .finish_non_exhaustive()
    }
}

struct Answer {
    body: Value,
    continuation: Option<String>,
}

impl AzureDevOpsClient {
    /// A client that sends `token` to `organization_url`. `http` must follow no
    /// redirects: Azure DevOps answers a bad token with a redirect to a
    /// sign-in page.
    #[must_use]
    pub fn new(organization_url: &str, token: &str, http: reqwest::Client) -> Self {
        Self {
            organization_url: organization_url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            http,
        }
    }

    fn request(&self, path: &str, query: &[(&str, &str)]) -> reqwest::RequestBuilder {
        let mut url = format!("{}/{path}?api-version={API_VERSION}", self.organization_url);
        for (name, value) in query {
            url.push('&');
            url.push_str(name);
            url.push('=');
            url.push_str(&percent_encode(value));
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(format!(":{}", self.token));
        let mut request = self.http.get(url).header("Accept", "application/json");
        if let Ok(mut value) = HeaderValue::from_str(&format!("Basic {encoded}")) {
            value.set_sensitive(true);
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        request
    }

    async fn answer(
        &self,
        path: &str,
        query: &[(&str, &str)],
        resource: &str,
    ) -> Result<Answer, ProviderError> {
        let response = self
            .request(path, query)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;
        let status = response.status().as_u16();
        let continuation = response
            .headers()
            .get("x-ms-continuationtoken")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        // why: Azure DevOps answers a bad token with 203 or a redirect to a sign-in page, not 401.
        if status == 203 || response.status().is_redirection() {
            return Err(ProviderError::Auth {
                provider: PROVIDER.to_owned(),
                reason: "Azure DevOps sent a sign-in page: the token is invalid or expired"
                    .to_owned(),
            });
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            let detail = refusal(status, &body).detail.replace(&self.token, "[redacted]");
            return Err(match status {
                401 | 403 => ProviderError::Auth { provider: PROVIDER.to_owned(), reason: detail },
                404 => ProviderError::NotFound {
                    provider: PROVIDER.to_owned(),
                    resource: resource.to_owned(),
                },
                429 => ProviderError::RateLimit { provider: PROVIDER.to_owned(), details: detail },
                _ => ProviderError::Api { provider: PROVIDER.to_owned(), status, message: detail },
            });
        }
        let body = response.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Answer { body, continuation })
    }

    async fn list(
        &self,
        path: &str,
        query: &[(&str, &str)],
        resource: &str,
    ) -> Result<Vec<Value>, ProviderError> {
        let mut items = Vec::new();
        let mut continuation: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut query = query.to_vec();
            if let Some(token) = &continuation {
                query.push(("continuationToken", token));
            }
            let answer = self.answer(path, &query, resource).await?;
            let Some(values) = answer.body["value"].as_array() else {
                return Err(ProviderError::Parse {
                    provider: PROVIDER.to_owned(),
                    reason: "no value list in the answer".to_owned(),
                });
            };
            items.extend(values.iter().cloned());
            continuation = answer.continuation;
            if continuation.is_none() {
                break;
            }
        }
        Ok(items)
    }

    /// The projects the token can read.
    #[instrument(skip_all)]
    pub async fn list_projects(&self) -> Result<Vec<Project>, ProviderError> {
        let top = PAGE_SIZE.to_string();
        let items = self.list("_apis/projects", &[("$top", &top)], "projects").await?;
        Ok(items
            .iter()
            .filter_map(|item| {
                Some(Project {
                    id: item["id"].as_str()?.to_owned(),
                    name: item["name"].as_str()?.to_owned(),
                })
            })
            .collect())
    }

    /// The repositories of `project`, or of every project.
    #[instrument(skip_all)]
    pub async fn list_repositories(
        &self,
        project: Option<&str>,
    ) -> Result<Vec<Repository>, ProviderError> {
        let path = project.map_or_else(
            || "_apis/git/repositories".to_owned(),
            |project| format!("{}/_apis/git/repositories", percent_encode(project)),
        );
        let items = self.list(&path, &[], project.unwrap_or("repositories")).await?;
        Ok(items.iter().filter_map(repository_of).collect())
    }

    fn repository_path(project: &str, repository: &str) -> String {
        format!("{}/_apis/git/repositories/{}", percent_encode(project), percent_encode(repository))
    }

    /// One repository.
    #[instrument(skip_all)]
    pub async fn get_repository(
        &self,
        project: &str,
        repository: &str,
    ) -> Result<Repository, ProviderError> {
        let name = format!("{project}/{repository}");
        let answer = self.answer(&Self::repository_path(project, repository), &[], &name).await?;
        repository_of(&answer.body).ok_or_else(|| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: "the answer names no repository".to_owned(),
        })
    }

    /// The branches of a repository.
    #[instrument(skip_all)]
    pub async fn list_branches(
        &self,
        project: &str,
        repository: &str,
    ) -> Result<Vec<Branch>, ProviderError> {
        let path = format!("{}/refs", Self::repository_path(project, repository));
        let top = REF_PAGE_SIZE.to_string();
        let items = self
            .list(
                &path,
                &[("filter", "heads/"), ("$top", &top)],
                &format!("{project}/{repository}"),
            )
            .await?;
        Ok(items
            .iter()
            .filter_map(|item| {
                Some(Branch {
                    name: item["name"].as_str()?.strip_prefix("refs/heads/")?.to_owned(),
                    commit_sha: item["objectId"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect())
    }

    /// A text file of a repository at a branch.
    #[instrument(skip_all)]
    pub async fn read_file(
        &self,
        project: &str,
        repository: &str,
        path: &str,
        branch: &str,
    ) -> Result<RepositoryFile, ProviderError> {
        let url = format!("{}/items", Self::repository_path(project, repository));
        let answer = self
            .answer(
                &url,
                &[
                    ("path", path),
                    ("includeContent", "true"),
                    ("includeContentMetadata", "true"),
                    ("versionDescriptor.version", branch),
                    ("versionDescriptor.versionType", "branch"),
                ],
                path,
            )
            .await?;
        if answer.body["isFolder"].as_bool() == Some(true) {
            return Err(ProviderError::NotFound {
                provider: PROVIDER.to_owned(),
                resource: format!("{path} (a directory)"),
            });
        }
        let binary = answer.body["contentMetadata"]["isBinary"].as_bool() == Some(true);
        let content = answer.body["content"].as_str();
        match content {
            _ if binary => Err(ProviderError::NotText {
                provider: PROVIDER.to_owned(),
                resource: path.to_owned(),
            }),
            Some(content) if content.len() <= MAX_FILE_BYTES => {
                Ok(RepositoryFile { path: path.to_owned(), content: content.to_owned() })
            }
            _ => Err(ProviderError::TooLarge {
                provider: PROVIDER.to_owned(),
                resource: path.to_owned(),
            }),
        }
    }

    /// The files changed between two commits, or `None` when the host names
    /// only some of them.
    #[instrument(skip_all)]
    pub async fn changed_files(
        &self,
        project: &str,
        repository: &str,
        base: &str,
        target: &str,
    ) -> Result<Option<Vec<String>>, ProviderError> {
        let path = format!("{}/diffs/commits", Self::repository_path(project, repository));
        let top = DIFF_LIMIT.to_string();
        let answer = self
            .answer(
                &path,
                &[
                    ("baseVersion", base),
                    ("baseVersionType", "commit"),
                    ("targetVersion", target),
                    ("targetVersionType", "commit"),
                    ("diffCommonCommit", "false"),
                    ("$top", &top),
                ],
                "the diff",
            )
            .await?;
        let Some(changes) = answer.body["changes"].as_array() else {
            return Ok(None);
        };
        if answer.body["allChangesIncluded"].as_bool() == Some(false) {
            return Ok(None);
        }
        Ok(Some(
            changes
                .iter()
                .filter(|change| change["item"]["isFolder"].as_bool() != Some(true))
                .filter_map(|change| change["item"]["path"].as_str())
                .map(|path| path.trim_start_matches('/').to_owned())
                .collect(),
        ))
    }

    /// Ask for the repositories the token can read, and count them.
    pub async fn check_connection(&self) -> Result<usize, ConnectionFailure> {
        let response = self
            .request("_apis/git/repositories", &[])
            .send()
            .await
            .map_err(|e| ConnectionFailure::other(Refusal::Unreachable, transport_words(&e)))?;
        let status = response.status().as_u16();
        if status == 203 || response.status().is_redirection() {
            return Err(ConnectionFailure::other(
                Refusal::ExpiredToken,
                "Azure DevOps sent a sign-in page: the token is invalid or expired",
            ));
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            let mut failure = refusal(status, &body);
            failure.detail = failure.detail.replace(&self.token, "[redacted]");
            return Err(failure);
        }
        crate::connection::count(response, Some("value")).await
    }
}

fn repository_of(item: &Value) -> Option<Repository> {
    Some(Repository {
        id: item["id"].as_str()?.to_owned(),
        name: item["name"].as_str()?.to_owned(),
        project: item["project"]["name"].as_str()?.to_owned(),
        default_branch: item["defaultBranch"]
            .as_str()
            .map(|branch| branch.trim_start_matches("refs/heads/").to_owned()),
        remote_url: item["remoteUrl"].as_str().unwrap_or_default().to_owned(),
    })
}
