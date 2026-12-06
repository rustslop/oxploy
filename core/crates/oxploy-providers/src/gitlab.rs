//! GitLab API client.

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::connection::ConnectionFailure;
use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::file::RepositoryFile;
use crate::token_refresh::{OAuthToken, RefreshError, percent_encode};
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};
use std::fmt::Write as _;

const PROVIDER: &str = "gitlab";

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// Information about a GitLab project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Full path with namespace (e.g. `group/project`).
    pub path_with_namespace: String,
    /// Whether the project is private.
    pub visibility: String,
    /// Default branch name.
    pub default_branch: String,
    /// Project description.
    pub description: Option<String>,
    /// HTTP clone URL.
    pub http_url_to_repo: String,
    /// SSH clone URL.
    pub ssh_url_to_repo: String,
}

/// A branch in a GitLab project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// A deployment on a GitLab project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Deployment ID.
    pub id: i64,
    /// The ref.
    pub r#ref: String,
    /// Environment name.
    pub environment: String,
    /// Description.
    pub description: Option<String>,
    /// Commit SHA.
    pub sha: String,
    /// Deployer username.
    pub deployer: String,
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// GitLab API client.
#[derive(Debug, Clone)]
pub struct GitLabClient {
    /// Base URL of the GitLab instance (e.g. `https://gitlab.com`).
    pub base_url: String,
    /// Private access token.
    pub token: String,
    /// Underlying HTTP client.
    client: reqwest::Client,
}

impl GitLabClient {
    /// Create a new GitLab client.
    pub fn new(base_url: &str, token: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());

        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            client,
        }
    }

    /// Build a Bearer authorization header value.
    #[allow(dead_code)]
    fn auth_header(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Get project information.
    /// List projects accessible to the authenticated user.
    #[instrument(skip_all)]
    pub async fn list_repositories(
        &self,
        page: Option<u32>,
        per_page: Option<u32>,
        search: Option<&str>,
    ) -> Result<Vec<RepoInfo>, ProviderError> {
        let mut url = format!("{}/api/v4/projects?membership=true", self.base_url);
        if let Some(p) = page {
            let _ = write!(url, "&page={p}");
        }
        if let Some(pp) = per_page {
            let _ = write!(url, "&per_page={pp}");
        }
        if let Some(s) = search {
            let _ = write!(url, "&search={}", urlencoding(s));
        }

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, "projects")?;

        let items: Vec<serde_json::Value> = resp.json().await.map_err(|e| {
            ProviderError::Parse { provider: PROVIDER.to_owned(), reason: e.to_string() }
        })?;

        let repos = items
            .into_iter()
            .map(|item| RepoInfo {
                path_with_namespace: item
                    .get("path_with_namespace")
                    .and_then(|f| f.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                visibility: item
                    .get("visibility")
                    .and_then(|v| v.as_str())
                    .unwrap_or("private")
                    .to_owned(),
                default_branch: item
                    .get("default_branch")
                    .and_then(|b| b.as_str())
                    .unwrap_or("main")
                    .to_owned(),
                description: item.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned()),
                http_url_to_repo: item
                    .get("http_url_to_repo")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                ssh_url_to_repo: item
                    .get("ssh_url_to_repo")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect();

        Ok(repos)
    }

    /// Ask for the projects the token may read, as a connection check.
    ///
    /// The first page is asked for (P10.S01): how many there are when GitLab
    /// answered, and its refusal in its own words when it did not.
    #[instrument(skip_all)]
    pub async fn check_connection(&self) -> Result<usize, ConnectionFailure> {
        let url = format!("{}/api/v4/projects?membership=true&page=1&per_page=100", self.base_url);
        let response = crate::connection::send(
            self.client.get(&url).header("PRIVATE-TOKEN", &self.token),
            &self.token,
        )
        .await?;
        crate::connection::count(response, None).await
    }

    /// Get a single project's info.
    ///
    /// `project` is the URL-encoded path (e.g. `group%2Fproject` or `group/project`).
    #[instrument(skip_all)]
    pub async fn get_repo(&self, project: &str) -> Result<RepoInfo, ProviderError> {
        let encoded = urlencoding(project);
        let url = format!("{}/api/v4/projects/{}", self.base_url, encoded);

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, project));
        }

        let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        Ok(RepoInfo {
            path_with_namespace: data
                .get("path_with_namespace")
                .and_then(|v| v.as_str())
                .unwrap_or(project)
                .to_owned(),
            visibility: data
                .get("visibility")
                .and_then(|v| v.as_str())
                .unwrap_or("private")
                .to_owned(),
            default_branch: data
                .get("default_branch")
                .and_then(|v| v.as_str())
                .unwrap_or("main")
                .to_owned(),
            description: data.get("description").and_then(|v| v.as_str()).map(|s| s.to_owned()),
            http_url_to_repo: data
                .get("http_url_to_repo")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
            ssh_url_to_repo: data
                .get("ssh_url_to_repo")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// List branches of a project.
    #[instrument(skip_all)]
    pub async fn list_branches(&self, project: &str) -> Result<Vec<Branch>, ProviderError> {
        let encoded = urlencoding(project);
        let url = format!("{}/api/v4/projects/{}/repository/branches", self.base_url, encoded);

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, project)?;

        let data: Vec<serde_json::Value> = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let branches = data
            .into_iter()
            .map(|v| Branch {
                name: v.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_owned(),
                commit_sha: v
                    .get("commit")
                    .and_then(|c| c.get("id"))
                    .and_then(|id| id.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect();

        Ok(branches)
    }

    /// Get a specific branch.
    #[instrument(skip_all)]
    pub async fn get_branch(&self, project: &str, branch: &str) -> Result<Branch, ProviderError> {
        let encoded = urlencoding(project);
        let url =
            format!("{}/api/v4/projects/{}/repository/branches/{branch}", self.base_url, encoded);

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, project)?;

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        Ok(Branch {
            name: v.get("name").and_then(|n| n.as_str()).unwrap_or(branch).to_owned(),
            commit_sha: v
                .get("commit")
                .and_then(|c| c.get("id"))
                .and_then(|id| id.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// Read a file of a project at `reference`, a branch, a tag or a commit
    /// (GIT-020): `GET /projects/:id/repository/files/:file_path?ref=:ref`.
    ///
    /// `project` is the path with its namespace, as `group/project`. A file
    /// that is not there is [`ProviderError::NotFound`].
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when GitLab could not be reached or answered
    /// anything but a file.
    #[instrument(skip_all)]
    pub async fn read_file(
        &self,
        project: &str,
        path: &str,
        reference: &str,
    ) -> Result<RepositoryFile, ProviderError> {
        let url = format!(
            "{}/api/v4/projects/{}/repository/files/{}?ref={}",
            self.base_url,
            percent_encode(project),
            percent_encode(path),
            percent_encode(reference)
        );

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, path));
        }

        let answer: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;
        crate::file::from_base64(PROVIDER, path, &answer)
    }

    /// List deployments of a project.
    #[instrument(skip_all)]
    pub async fn list_deployments(&self, project: &str) -> Result<Vec<Deployment>, ProviderError> {
        let encoded = urlencoding(project);
        let url = format!("{}/api/v4/projects/{}/deployments", self.base_url, encoded);

        let resp = self
            .client
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, project)?;

        let data: Vec<serde_json::Value> = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let deployments = data
            .into_iter()
            .map(|v| {
                let sha = v.get("sha").and_then(|s| s.as_str()).unwrap_or_default().to_owned();
                let deployer = v
                    .get("user")
                    .and_then(|u| u.get("username"))
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Deployment {
                    id: v.get("id").and_then(|i| i.as_i64()).unwrap_or(0),
                    r#ref: v.get("ref").and_then(|r| r.as_str()).unwrap_or_default().to_owned(),
                    environment: v
                        .get("environment")
                        .and_then(|e| e.as_str())
                        .unwrap_or("production")
                        .to_owned(),
                    description: v
                        .get("description")
                        .and_then(|d| d.as_str())
                        .map(|s| s.to_owned()),
                    sha,
                    deployer,
                }
            })
            .collect();

        Ok(deployments)
    }

    /// Create a webhook on a project.
    #[instrument(skip_all)]
    pub async fn create_webhook(
        &self,
        project: &str,
        url: &str,
        events: &[String],
    ) -> Result<Webhook, ProviderError> {
        let encoded = urlencoding(project);
        let api_url = format!("{}/api/v4/projects/{}/hooks", self.base_url, encoded);

        // Convert event names to GitLab push/merge_request/tag_push etc.
        let gl_events = convert_events_gitlab(events);

        let body = serde_json::json!({
            "url": url,
            "token": "",
            "push_events": gl_events.contains(&"push"),
            "merge_requests_events": gl_events.contains(&"merge_request"),
            "tag_push_events": gl_events.contains(&"tag_push"),
            "issues_events": gl_events.contains(&"issues"),
            "enable_ssl_verification": true,
        });

        let resp = self
            .client
            .post(&api_url)
            .header("PRIVATE-TOKEN", &self.token)
            .json(&body)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, project)?;

        let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        Ok(Webhook {
            id: data.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
            url: url.to_owned(),
            events: events.to_vec(),
        })
    }

    /// Delete a webhook from a project.
    #[instrument(skip_all)]
    pub async fn delete_webhook(&self, project: &str, hook_id: i64) -> Result<(), ProviderError> {
        let encoded = urlencoding(project);
        let url = format!("{}/api/v4/projects/{}/hooks/{hook_id}", self.base_url, encoded);

        let resp = self
            .client
            .delete(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp, project)?;
        Ok(())
    }

    /// The page a member is sent to, to let Oxploy read their GitLab: the
    /// authorization code grant of GitLab. `state` is what GitLab gives back
    /// with the code, and is left out when empty.
    #[must_use]
    pub fn authorize_url(
        base_url: &str,
        application_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> String {
        let base = base_url.trim_end_matches('/');
        let mut url = format!(
            "{base}/oauth/authorize?client_id={}&redirect_uri={}&response_type=code",
            percent_encode(application_id),
            percent_encode(redirect_uri),
        );
        if !state.is_empty() {
            let _ = write!(url, "&state={}", percent_encode(state));
        }
        url
    }

    /// Exchange the code GitLab gave a member for an access token and a
    /// refresh token: `POST {base_url}/oauth/token` with
    /// `grant_type=authorization_code`.
    ///
    /// # Errors
    ///
    /// Returns a [`RefreshError`] when GitLab refuses the code, cannot be
    /// reached, or answers anything but a token.
    #[instrument(skip_all, fields(provider = PROVIDER))]
    pub async fn exchange_code(
        base_url: &str,
        application_id: &str,
        secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthToken, RefreshError> {
        let url = format!("{}/oauth/token", base_url.trim_end_matches('/'));
        let answer = http()
            .post(&url)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("client_id", application_id),
                ("client_secret", secret),
            ])
            .send()
            .await;
        token_answer(PROVIDER, answer, &[secret, code]).await
    }

    /// Ask GitLab for a new access token with a refresh token: `POST
    /// {base_url}/oauth/token` with `grant_type=refresh_token`. GitLab takes
    /// the refresh token with the request: the answer carries the next one.
    ///
    /// # Errors
    ///
    /// Returns a [`RefreshError`] when GitLab refuses the refresh token,
    /// cannot be reached, or answers anything but a token.
    #[instrument(skip_all, fields(provider = PROVIDER))]
    pub async fn refresh_access_token(
        base_url: &str,
        application_id: &str,
        secret: &str,
        refresh_token: &str,
    ) -> Result<OAuthToken, RefreshError> {
        let url = format!("{}/oauth/token", base_url.trim_end_matches('/'));
        let answer = http()
            .post(&url)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("client_id", application_id),
                ("client_secret", secret),
            ])
            .send()
            .await;
        token_answer(PROVIDER, answer, &[secret, refresh_token]).await
    }

    /// Parse an incoming GitLab webhook payload.
    ///
    /// Verifies the `X-Gitlab-Token` header when `secret` is `Some`.
    pub fn parse_webhook_payload(
        headers: &reqwest::header::HeaderMap,
        body: &[u8],
        secret: Option<&str>,
    ) -> Result<WebhookEvent, ProviderError> {
        if let Some(secret) = secret {
            let token =
                crate::webhook::header_value_str(headers, "x-gitlab-token").ok_or_else(|| {
                    ProviderError::InvalidSignature {
                        provider: "gitlab".to_owned(),
                        reason: "missing X-Gitlab-Token header".to_owned(),
                    }
                })?;
            if token != secret {
                return Err(ProviderError::InvalidSignature {
                    provider: "gitlab".to_owned(),
                    reason: "token mismatch".to_owned(),
                });
            }
        }

        let body_str = std::str::from_utf8(body).map_err(|e| ProviderError::Parse {
            provider: "gitlab".to_owned(),
            reason: e.to_string(),
        })?;

        let value: serde_json::Value = serde_json::from_str(body_str).map_err(|e| {
            ProviderError::Parse { provider: "gitlab".to_owned(), reason: e.to_string() }
        })?;

        let event_type =
            crate::webhook::header_value_str(headers, "x-gitlab-event").unwrap_or_default();

        let (kind, r#ref, commit_sha) = match event_type.as_str() {
            "Push Hook" => {
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
            "Tag Push Hook" => {
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Tag, r, sha)
            }
            "Merge Request Hook" => {
                let mr = value
                    .get("object_attributes")
                    .or_else(|| value.get("merge_request"))
                    .unwrap_or(&value);
                let r = mr.get("source_branch").and_then(|b| b.as_str()).map(|s| s.to_owned());
                let sha = mr
                    .get("last_commit")
                    .and_then(|c| c.get("id"))
                    .and_then(|id| id.as_str())
                    .map(|s| s.to_owned());
                (WebhookEventKind::PullRequest, r, sha)
            }
            other => {
                tracing::debug!(event_type = other, "unhandled GitLab webhook event type");
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
        };

        let repo_name = value
            .get("project")
            .and_then(|p| p.get("path_with_namespace"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();

        Ok(WebhookEvent {
            provider: GitProvider::Gitlab,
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

/// A client for the token endpoint. Refreshes are rare, so each request
/// builds its own.
pub(crate) fn http() -> reqwest::Client {
    reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new())
}

/// Read a token endpoint's answer, whatever the host.
pub(crate) async fn token_answer(
    provider: &str,
    answer: Result<reqwest::Response, reqwest::Error>,
    secrets: &[&str],
) -> Result<OAuthToken, RefreshError> {
    match answer {
        Ok(response) => crate::token_refresh::read_token(provider, response, secrets).await,
        Err(error) => Err(crate::token_refresh::unreachable(&error)),
    }
}

fn urlencoding(s: &str) -> String {
    s.replace('/', "%2F")
}

fn convert_events_gitlab(events: &[String]) -> Vec<&'static str> {
    events
        .iter()
        .filter_map(|e| match e.as_str() {
            "push" => Some("push"),
            "pull_request" => Some("merge_request"),
            "tag" => Some("tag_push"),
            "issues" => Some("issues"),
            _ => None,
        })
        .collect()
}

fn check_status(
    provider: &str,
    resp: &reqwest::Response,
    resource: &str,
) -> Result<(), ProviderError> {
    let status = resp.status().as_u16();
    if resp.status().is_success() {
        return Ok(());
    }
    // We can't read the body here since the response is borrowed, so use a generic message.
    Err(classify_status(provider, status, "request failed", resource))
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
