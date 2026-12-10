//! Bitbucket API client.

#![allow(clippy::match_same_arms)]

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::connection::ConnectionFailure;
use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::file::RepositoryFile;
use crate::token_refresh::percent_encode;
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};
use std::fmt::Write as _;

const PROVIDER: &str = "bitbucket";
const BITBUCKET_API: &str = "https://api.bitbucket.org/2.0";

/// The user a repository is cloned with an API token as, in place of the
/// Bitbucket username: `https://x-bitbucket-api-token-auth:{token}@...`
/// (Bitbucket Cloud, "Using API tokens").
pub const CLONE_TOKEN_USER: &str = "x-bitbucket-api-token-auth";

/// What is said of a provider that still authenticates with an app password.
/// Bitbucket Cloud is replacing app passwords with API tokens; the ones that
/// exist keep working.
pub const APP_PASSWORD_DEPRECATION: &str = "Bitbucket Cloud app passwords are deprecated \
 upstream and are being replaced by API tokens. This provider keeps working with its app  password; store an API token for it.";

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// Information about a Bitbucket repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Full name (e.g. `workspace/repo-slug`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Main branch name.
    pub main_branch: String,
    /// Description.
    pub description: Option<String>,
    /// Clone links.
    pub clone_links: Vec<CloneLink>,
}

/// A clone link for a repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloneLink {
    /// Name of the link (e.g. `https`, `ssh`).
    pub name: String,
    /// The URL.
    pub href: String,
}

/// A branch in a Bitbucket repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// A deployment on a Bitbucket repository (emulated).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Deployment ID.
    pub id: i64,
    /// The ref.
    pub r#ref: String,
    /// Environment.
    pub environment: String,
    /// Description.
    pub description: Option<String>,
    /// Commit SHA.
    pub sha: String,
    /// Creator username.
    pub creator: String,
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Bitbucket API client.
#[derive(Debug, Clone)]
pub struct BitbucketClient {
    /// Bitbucket username.
    pub username: String,
    /// App password.
    pub app_password: String,
    /// API token (Bearer) — preferred over the deprecated app-password flow
    /// (notifications-git task 9).
    pub api_token: Option<String>,
    /// HTTP client.
    client: reqwest::Client,
}

impl BitbucketClient {
    /// Create a new Bitbucket client authenticated with username + app password.
    pub fn new(username: &str, app_password: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self {
            username: username.to_owned(),
            app_password: app_password.to_owned(),
            api_token: None,
            client,
        }
    }

    /// Create a Bitbucket client authenticated with an API token.
    ///
    /// An API token goes as `Authorization: Bearer {token}`, as Bitbucket
    /// Cloud's "Using API tokens" reads, and needs no Atlassian account
    /// email. It is the replacement for the deprecated app-password flow
    /// (notifications-git task 9, git-provider.ts:73, P10.S03).
    pub fn with_api_token(api_token: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self {
            username: String::new(),
            app_password: String::new(),
            api_token: Some(api_token.to_owned()),
            client,
        }
    }

    /// Whether the client authenticates with an app password, which
    /// Bitbucket Cloud is replacing with API tokens.
    #[must_use]
    pub fn uses_app_password(&self) -> bool {
        self.api_token.is_none()
    }

    fn auth_header(&self) -> String {
        if let Some(token) = &self.api_token {
            return format!("Bearer {token}");
        }
        let credentials = format!("{}:{}", self.username, self.app_password);
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, credentials);
        format!("Basic {encoded}")
    }

    /// Get repository information.
    ///
    /// `repo_slug` should be `{workspace}/{repo_slug}`.
    #[instrument(skip_all)]
    pub async fn get_repo(&self, repo_slug: &str) -> Result<RepoInfo, ProviderError> {
        let url = format!("{BITBUCKET_API}/repositories/{repo_slug}");

        let resp = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, repo_slug));
        }

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let full_name = v.get("full_name").and_then(|f| f.as_str()).unwrap_or(repo_slug).to_owned();

        let private = v.get("is_private").and_then(|p| p.as_bool()).unwrap_or(false);

        let main_branch = v
            .get("mainbranch")
            .and_then(|m| m.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("main")
            .to_owned();

        let description = v.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned());

        let clone_links =
            v.get("links").and_then(|l| l.get("clone")).and_then(|c| c.as_array()).map_or_default(
                |arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let name = item.get("name")?.as_str()?.to_owned();
                            let href = item.get("href")?.as_str()?.to_owned();
                            Some(CloneLink { name, href })
                        })
                        .collect()
                },
            );

        Ok(RepoInfo { full_name, private, main_branch, description, clone_links })
    }

    /// List repositories accessible to the authenticated user.
    ///
    /// Queries `GET /2.0/repositories?role=member` with optional workspace filter
    /// and pagination.
    #[instrument(skip_all)]
    pub async fn list_repositories(
        &self,
        workspace: Option<&str>,
        page: Option<u32>,
        pagelen: Option<u32>,
    ) -> Result<Vec<RepoInfo>, ProviderError> {
        let mut url = format!("{BITBUCKET_API}/repositories?role=member");
        if let Some(ws) = workspace {
            let _ = write!(url, "&workspace={ws}");
        }
        if let Some(p) = page {
            let _ = write!(url, "&page={p}");
        }
        if let Some(pl) = pagelen {
            let _ = write!(url, "&pagelen={pl}");
        }

        let resp = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let values = v.get("values").and_then(|v| v.as_array()).cloned().unwrap_or_default();

        let repos = values
            .into_iter()
            .map(|item| {
                let full_name =
                    item.get("full_name").and_then(|f| f.as_str()).unwrap_or_default().to_owned();
                let private = item.get("is_private").and_then(|p| p.as_bool()).unwrap_or(false);
                let main_branch = item
                    .get("mainbranch")
                    .and_then(|m| m.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("main")
                    .to_owned();
                let description =
                    item.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned());
                let clone_links = item
                    .get("links")
                    .and_then(|l| l.get("clone"))
                    .and_then(|c| c.as_array())
                    .map_or_default(|arr| {
                        arr.iter()
                            .map(|link| {
                                let name =
                                    link.get("name").and_then(|n| n.as_str()).unwrap_or_default();
                                let href =
                                    link.get("href").and_then(|h| h.as_str()).unwrap_or_default();
                                CloneLink { name: name.to_owned(), href: href.to_owned() }
                            })
                            .collect()
                    });

                RepoInfo { full_name, private, main_branch, description, clone_links }
            })
            .collect();

        Ok(repos)
    }

    /// Ask for the repositories the credentials may read, as a check.
    ///
    /// The first page is asked for, as a connection check (P10.S01): how
    /// many there are when Bitbucket answered, and its refusal in its own
    /// words when it did not.
    #[instrument(skip_all)]
    pub async fn check_connection(&self) -> Result<usize, ConnectionFailure> {
        let url = format!("{BITBUCKET_API}/repositories?role=member&page=1&pagelen=100");
        let secret = self.api_token.as_deref().unwrap_or(&self.app_password);
        let response = crate::connection::send(
            self.client.get(&url).header("Authorization", self.auth_header()),
            secret,
        )
        .await?;
        crate::connection::count(response, Some("values")).await
    }

    /// List branches of a repository.
    #[instrument(skip_all)]
    pub async fn list_branches(&self, repo_slug: &str) -> Result<Vec<Branch>, ProviderError> {
        let url = format!("{BITBUCKET_API}/repositories/{repo_slug}/refs/branches");

        let resp = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let values = v.get("values").and_then(|v| v.as_array()).cloned().unwrap_or_default();

        let branches = values
            .into_iter()
            .map(|item| {
                let name = item.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_owned();
                let sha = item
                    .get("target")
                    .and_then(|t| t.get("hash"))
                    .and_then(|h| h.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Branch { name, commit_sha: sha }
            })
            .collect();

        Ok(branches)
    }

    /// Get a specific branch.
    #[instrument(skip_all)]
    pub async fn get_branch(&self, repo_slug: &str, branch: &str) -> Result<Branch, ProviderError> {
        let encoded_branch = branch.replace('/', "%2F");
        let url =
            format!("{BITBUCKET_API}/repositories/{repo_slug}/refs/branches/{encoded_branch}");

        let resp = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        Ok(Branch {
            name: v.get("name").and_then(|n| n.as_str()).unwrap_or(branch).to_owned(),
            commit_sha: v
                .get("target")
                .and_then(|t| t.get("hash"))
                .and_then(|h| h.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// Read a file of a repository at `reference`, a branch, a tag or a
    /// commit (GIT-020): `GET /repositories/{repo_slug}/src/{commit}/{path}`.
    ///
    /// Bitbucket answers the content as it is, not encoded. A file that is
    /// not there is [`ProviderError::NotFound`]. A directory is answered
    /// with its listing, as Bitbucket does, which is not a file and comes
    /// back as [`ProviderError::NotText`] or as whatever text it listed.
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when Bitbucket could not be reached or answered
    /// anything but a file.
    #[instrument(skip_all)]
    pub async fn read_file(
        &self,
        repo_slug: &str,
        path: &str,
        reference: &str,
    ) -> Result<RepositoryFile, ProviderError> {
        let url = format!(
            "{BITBUCKET_API}/repositories/{repo_slug}/src/{}/{}",
            percent_encode(reference),
            crate::file::path_of(path)
        );

        let resp = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, path));
        }
        let too_large =
            |resource: String| ProviderError::TooLarge { provider: PROVIDER.to_owned(), resource };
        let most = u64::try_from(crate::file::MAX_FILE_BYTES).unwrap_or(u64::MAX);
        if resp.content_length().is_some_and(|length| length > most) {
            return Err(too_large(path.to_owned()));
        }
        let bytes = resp.bytes().await.map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;
        crate::file::from_text(PROVIDER, path, bytes.to_vec())
    }

    /// List deployments.
    ///
    /// Note: Bitbucket Cloud has no native deployments API in v2. Returns empty.
    #[instrument(skip_all)]
    pub async fn list_deployments(
        &self,
        _repo_slug: &str,
    ) -> Result<Vec<Deployment>, ProviderError> {
        Ok(vec![])
    }

    /// Create a webhook on a repository.
    #[instrument(skip_all)]
    pub async fn create_webhook(
        &self,
        repo_slug: &str,
        url: &str,
        events: &[String],
    ) -> Result<Webhook, ProviderError> {
        let api_url = format!("{BITBUCKET_API}/repositories/{repo_slug}/hooks");

        let bb_events = convert_events_bitbucket(events);

        let body = serde_json::json!({
            "description": "oxploy webhook",
            "url": url,
            "active": true,
            "events": bb_events,
        });

        let resp = self
            .client
            .post(&api_url)
            .header("Authorization", self.auth_header())
            .json(&body)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

        let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let uuid = data
            .get("uuid")
            .and_then(|u| u.as_str())
            .unwrap_or("{}")
            .trim_start_matches('{')
            .trim_end_matches('}');

        let id = uuid.parse::<i64>().unwrap_or(0);

        Ok(Webhook { id, url: url.to_owned(), events: events.to_vec() })
    }

    /// Delete a webhook from a repository.
    #[instrument(skip_all)]
    pub async fn delete_webhook(&self, repo_slug: &str, hook_id: i64) -> Result<(), ProviderError> {
        let uuid = format!("{{{hook_id}}}");
        let encoded_uuid = base64_urlsafe(&uuid);
        let url = format!("{BITBUCKET_API}/repositories/{repo_slug}/hooks/{encoded_uuid}");

        let resp = self
            .client
            .delete(&url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;
        Ok(())
    }

    /// Parse an incoming Bitbucket webhook payload.
    pub fn parse_webhook_payload(
        headers: &reqwest::header::HeaderMap,
        body: &[u8],
        _secret: Option<&str>,
    ) -> Result<WebhookEvent, ProviderError> {
        let body_str = std::str::from_utf8(body).map_err(|e| ProviderError::Parse {
            provider: "bitbucket".to_owned(),
            reason: e.to_string(),
        })?;

        let value: serde_json::Value = serde_json::from_str(body_str).map_err(|e| {
            ProviderError::Parse { provider: "bitbucket".to_owned(), reason: e.to_string() }
        })?;

        let event_key =
            crate::webhook::header_value_str(headers, "x-event-key").unwrap_or_default();

        let (kind, r#ref, commit_sha) = match event_key.as_str() {
            "repo:push" => {
                let r = value
                    .get("push")
                    .and_then(|p| p.get("changes"))
                    .and_then(|c| c.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|c| c.get("new"))
                    .and_then(|n| n.get("name"))
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_owned());
                let sha = value
                    .get("push")
                    .and_then(|p| p.get("changes"))
                    .and_then(|c| c.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|c| c.get("new"))
                    .and_then(|n| n.get("target"))
                    .and_then(|t| t.get("hash"))
                    .and_then(|h| h.as_str())
                    .map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
            "pullrequest:created" | "pullrequest:updated" | "pullrequest:fulfilled" => {
                let pr = value.get("pullrequest").unwrap_or(&value);
                let r = pr
                    .get("source")
                    .and_then(|s| s.get("branch"))
                    .and_then(|b| b.get("name"))
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_owned());
                let sha = pr
                    .get("source")
                    .and_then(|s| s.get("commit"))
                    .and_then(|c| c.get("hash"))
                    .and_then(|h| h.as_str())
                    .map(|s| s.to_owned());
                (WebhookEventKind::PullRequest, r, sha)
            }
            other => {
                tracing::debug!(event_type = other, "unhandled Bitbucket webhook event type");
                (WebhookEventKind::Push, None, None)
            }
        };

        let repo_name = value
            .get("repository")
            .and_then(|r| r.get("full_name"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();

        Ok(WebhookEvent {
            provider: GitProvider::Bitbucket,
            kind,
            repository: repo_name,
            r#ref,
            commit_sha,
            raw_body: value,
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn convert_events_bitbucket(events: &[String]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e.as_str() {
            "push" => Some("repo:push".to_owned()),
            "pull_request" => Some("pullrequest:created".to_owned()),
            "tag" => Some("repo:push".to_owned()),
            _ => None,
        })
        .collect()
}

fn base64_urlsafe(input: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(input.as_bytes())
}

fn check_status(provider: &str, resp: &reqwest::Response) -> Result<(), ProviderError> {
    let status = resp.status().as_u16();
    if status >= 400 {
        let body = format!("HTTP {status}");
        return Err(classify_status(provider, status, &body, ""));
    }
    Ok(())
}

fn classify_status(provider: &str, status: u16, body: &str, resource: &str) -> ProviderError {
    match status {
        401 | 403 => ProviderError::Auth { provider: provider.to_owned(), reason: body.to_owned() },
        404 => {
            ProviderError::NotFound { provider: provider.to_owned(), resource: resource.to_owned() }
        }
        429 => ProviderError::RateLimit { provider: provider.to_owned(), details: body.to_owned() },
        _ => ProviderError::Api { provider: provider.to_owned(), status, message: body.to_owned() },
    }
}
