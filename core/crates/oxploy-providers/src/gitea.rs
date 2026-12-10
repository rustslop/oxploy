//! Gitea API client.

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::connection::ConnectionFailure;
use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::file::RepositoryFile;
use crate::gitlab::{http, token_answer};
use crate::token_refresh::{OAuthToken, RefreshError, percent_encode};
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};
use std::fmt::Write as _;

const PROVIDER: &str = "gitea";

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// Information about a Gitea repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Default branch name.
    pub default_branch: String,
    /// Description.
    pub description: Option<String>,
    /// Clone URL (HTTPS).
    pub clone_url: String,
    /// SSH clone URL.
    pub ssh_url: String,
}

/// A branch in a Gitea repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// A deployment on a Gitea repository (emulated — Gitea has no native deployments).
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

/// Gitea API client.
#[derive(Debug, Clone)]
pub struct GiteaClient {
    /// Base URL (e.g. `https://gitea.example.com`).
    pub base_url: String,
    /// Personal access token.
    pub token: String,
    /// HTTP client.
    client: reqwest::Client,
}

impl GiteaClient {
    /// Create a new Gitea client.
    pub fn new(base_url: &str, token: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            client,
        }
    }

    /// Get repository information.
    #[instrument(skip_all)]
    pub async fn get_repo(&self, owner: &str, repo: &str) -> Result<RepoInfo, ProviderError> {
        let url = format!("{}/api/v1/repos/{owner}/{repo}", self.base_url);

        let resp = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, &format!("{owner}/{repo}")));
        }

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        Ok(RepoInfo {
            full_name: v
                .get("full_name")
                .and_then(|n| n.as_str())
                .unwrap_or(&format!("{owner}/{repo}"))
                .to_owned(),
            private: v.get("private").and_then(|p| p.as_bool()).unwrap_or(false),
            default_branch: v
                .get("default_branch")
                .and_then(|b| b.as_str())
                .unwrap_or("main")
                .to_owned(),
            description: v.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned()),
            clone_url: v.get("clone_url").and_then(|c| c.as_str()).unwrap_or_default().to_owned(),
            ssh_url: v.get("ssh_url").and_then(|s| s.as_str()).unwrap_or_default().to_owned(),
        })
    }

    /// List repositories accessible to the authenticated user.
    #[instrument(skip_all)]
    pub async fn list_repositories(
        &self,
        page: Option<u32>,
        limit: Option<u32>,
    ) -> Result<Vec<RepoInfo>, ProviderError> {
        let mut url = format!("{}/api/v1/user/repos", self.base_url);
        if let Some(p) = page {
            let _ = write!(url, "?page={p}");
        }
        if let Some(l) = limit {
            let _ = write!(url, "&limit={l}");
        }

        let resp = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

        let items: Vec<serde_json::Value> = resp.json().await.map_err(|e| {
            ProviderError::Parse { provider: PROVIDER.to_owned(), reason: e.to_string() }
        })?;

        let repos = items
            .into_iter()
            .map(|item| RepoInfo {
                full_name: item
                    .get("full_name")
                    .and_then(|f| f.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                private: item.get("private").and_then(|p| p.as_bool()).unwrap_or(false),
                default_branch: item
                    .get("default_branch")
                    .and_then(|b| b.as_str())
                    .unwrap_or("main")
                    .to_owned(),
                description: item.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned()),
                clone_url: item
                    .get("clone_url")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                ssh_url: item
                    .get("ssh_url")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect();

        Ok(repos)
    }

    /// Ask for the repositories the token may read, as a connection check.
    ///
    /// The first page is asked for (P10.S01): how many there are when Gitea
    /// answered, and its refusal in its own words when it did not.
    #[instrument(skip_all)]
    pub async fn check_connection(&self) -> Result<usize, ConnectionFailure> {
        let url = format!("{}/api/v1/user/repos?page=1&limit=50", self.base_url);
        let response = crate::connection::send(
            self.client.get(&url).header("Authorization", format!("token {}", self.token)),
            &self.token,
        )
        .await?;
        crate::connection::count(response, None).await
    }

    /// List branches of a repository.
    #[instrument(skip_all)]
    pub async fn list_branches(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<Branch>, ProviderError> {
        let url = format!("{}/api/v1/repos/{owner}/{repo}/branches", self.base_url);

        let resp = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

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
    pub async fn get_branch(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Result<Branch, ProviderError> {
        let url = format!("{}/api/v1/repos/{owner}/{repo}/branches/{branch}", self.base_url);

        let resp = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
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
                .get("commit")
                .and_then(|c| c.get("id"))
                .and_then(|id| id.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// Read a file of a repository at `reference`, a branch, a tag or a
    /// commit (GIT-020): `GET /repos/{owner}/{repo}/contents/{path}?ref=`.
    ///
    /// `owner` and `repo` are the two path segments Gitea is asked for. A
    /// file that is not there, or a path that is a directory, is
    /// [`ProviderError::NotFound`].
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when Gitea could not be reached or answered
    /// anything but a file.
    #[instrument(skip_all)]
    pub async fn read_file(
        &self,
        owner: &str,
        repo: &str,
        path: &str,
        reference: &str,
    ) -> Result<RepositoryFile, ProviderError> {
        let url = format!(
            "{}/api/v1/repos/{owner}/{repo}/contents/{}?ref={}",
            self.base_url,
            crate::file::path_of(path),
            percent_encode(reference)
        );

        let resp = self
            .client
            .get(&url)
            .header("Authorization", format!("token {}", self.token))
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

    /// List deployments.
    ///
    /// Note: Gitea does not have a native deployments API. This returns an
    /// empty list.
    #[instrument(skip_all)]
    pub async fn list_deployments(
        &self,
        _owner: &str,
        _repo: &str,
    ) -> Result<Vec<Deployment>, ProviderError> {
        // Gitea has no deployments API — return empty.
        Ok(vec![])
    }

    /// Create a webhook on a repository.
    #[instrument(skip_all)]
    pub async fn create_webhook(
        &self,
        owner: &str,
        repo: &str,
        url: &str,
        events: &[String],
    ) -> Result<Webhook, ProviderError> {
        let api_url = format!("{}/api/v1/repos/{owner}/{repo}/hooks", self.base_url);

        let body = serde_json::json!({
            "type": "gitea",
            "config": {
                "url": url,
                "content_type": "json",
            },
            "events": events,
            "active": true,
        });

        let resp = self
            .client
            .post(&api_url)
            .header("Authorization", format!("token {}", self.token))
            .json(&body)
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;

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

    /// Delete a webhook from a repository.
    #[instrument(skip_all)]
    pub async fn delete_webhook(
        &self,
        owner: &str,
        repo: &str,
        hook_id: i64,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/api/v1/repos/{owner}/{repo}/hooks/{hook_id}", self.base_url);

        let resp = self
            .client
            .delete(&url)
            .header("Authorization", format!("token {}", self.token))
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        check_status(PROVIDER, &resp)?;
        Ok(())
    }

    /// The page a member is sent to, to let Oxploy read their Gitea: the
    /// authorization code grant of Gitea. `state` is what Gitea gives back
    /// with the code, and is left out when empty.
    #[must_use]
    pub fn authorize_url(
        base_url: &str,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
    ) -> String {
        let base = base_url.trim_end_matches('/');
        let mut url = format!(
            "{base}/login/oauth/authorize?client_id={}&redirect_uri={}&response_type=code",
            percent_encode(client_id),
            percent_encode(redirect_uri),
        );
        if !state.is_empty() {
            let _ = write!(url, "&state={}", percent_encode(state));
        }
        url
    }

    /// Exchange the code Gitea gave a member for an access token and a
    /// refresh token: `POST {base_url}/login/oauth/access_token` with
    /// `grant_type=authorization_code`. Gitea answers JSON only to a request
    /// that asks for it.
    ///
    /// # Errors
    ///
    /// Returns a [`RefreshError`] when Gitea refuses the code, cannot be
    /// reached, or answers anything but a token.
    #[instrument(skip_all, fields(provider = PROVIDER))]
    pub async fn exchange_code(
        base_url: &str,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthToken, RefreshError> {
        let url = format!("{}/login/oauth/access_token", base_url.trim_end_matches('/'));
        let answer = http()
            .post(&url)
            .header("Accept", "application/json")
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("client_id", client_id),
                ("client_secret", client_secret),
            ])
            .send()
            .await;
        token_answer(PROVIDER, answer, &[client_secret, code]).await
    }

    /// Ask Gitea for a new access token with a refresh token: `POST
    /// {base_url}/login/oauth/access_token` with `grant_type=refresh_token`.
    /// Gitea takes the refresh token with the request: the answer carries the
    /// next one.
    ///
    /// # Errors
    ///
    /// Returns a [`RefreshError`] when Gitea refuses the refresh token,
    /// cannot be reached, or answers anything but a token.
    #[instrument(skip_all, fields(provider = PROVIDER))]
    pub async fn refresh_access_token(
        base_url: &str,
        client_id: &str,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<OAuthToken, RefreshError> {
        let url = format!("{}/login/oauth/access_token", base_url.trim_end_matches('/'));
        let answer = http()
            .post(&url)
            .header("Accept", "application/json")
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("client_id", client_id),
                ("client_secret", client_secret),
            ])
            .send()
            .await;
        token_answer(PROVIDER, answer, &[client_secret, refresh_token]).await
    }

    /// Parse an incoming Gitea webhook payload.
    pub fn parse_webhook_payload(
        headers: &reqwest::header::HeaderMap,
        body: &[u8],
        _secret: Option<&str>,
    ) -> Result<WebhookEvent, ProviderError> {
        let body_str = std::str::from_utf8(body).map_err(|e| ProviderError::Parse {
            provider: "gitea".to_owned(),
            reason: e.to_string(),
        })?;

        let value: serde_json::Value = serde_json::from_str(body_str).map_err(|e| {
            ProviderError::Parse { provider: "gitea".to_owned(), reason: e.to_string() }
        })?;

        let event_type = crate::webhook::header_value_str(headers, "x-gitea-event")
            .or_else(|| crate::webhook::header_value_str(headers, "x-gogs-event"))
            .unwrap_or_default();

        let (kind, r#ref, commit_sha) = match event_type.as_str() {
            "push" => {
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
            "create" => {
                let ref_type = value.get("ref_type").and_then(|v| v.as_str()).unwrap_or("");
                let kind =
                    if ref_type == "tag" { WebhookEventKind::Tag } else { WebhookEventKind::Push };
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (kind, r, sha)
            }
            "pull_request" => {
                let pr = value.get("pull_request").unwrap_or(&value);
                let r = pr
                    .get("head")
                    .and_then(|h| h.get("ref"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned());
                let sha = pr
                    .get("head")
                    .and_then(|h| h.get("sha"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned());
                (WebhookEventKind::PullRequest, r, sha)
            }
            other => {
                tracing::debug!(event_type = other, "unhandled Gitea webhook event type");
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
        };

        let repo_name = value
            .get("repository")
            .and_then(|r| r.get("full_name"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();

        Ok(WebhookEvent {
            provider: GitProvider::Gitea,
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
