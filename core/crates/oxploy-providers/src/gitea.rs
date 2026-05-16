//! Gitea API client.

#![allow(clippy::missing_errors_doc, clippy::redundant_closure, clippy::unused_async)]

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};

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

/// Response from an OAuth authorization code exchange or token refresh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthTokenResponse {
    /// The access token.
    pub access_token: String,
    /// Token type (usually `bearer`).
    pub token_type: String,
    /// Seconds until the token expires (if provided by the provider).
    pub expires_in: Option<i64>,
    /// Refresh token (if provided by the provider).
    pub refresh_token: Option<String>,
    /// Granted scope(s).
    pub scope: Option<String>,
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
            url.push_str(&format!("?page={p}"));
        }
        if let Some(l) = limit {
            url.push_str(&format!("&limit={l}"));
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

    /// Build the OAuth 2.0 authorization URL for a Gitea instance.
    ///
    /// Returns `{base_url}/login/oauth/authorize?client_id=...&redirect_uri=...&response_type=code`.
    pub fn authorize_url(base_url: &str, client_id: &str, redirect_uri: &str) -> String {
        let base = base_url.trim_end_matches('/');
        format!(
            "{base}/login/oauth/authorize?client_id={}&redirect_uri={}&response_type=code",
            percent_encode(client_id),
            percent_encode(redirect_uri),
        )
    }

    /// Exchange an OAuth authorization code for an access token.
    ///
    /// POSTs to `{base_url}/login/oauth/access_token` with form parameters
    /// `grant_type=authorization_code`, `code`, `redirect_uri`, `client_id`, `client_secret`.
    pub async fn exchange_code(
        client: &reqwest::Client,
        base_url: &str,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthTokenResponse, ProviderError> {
        let base = base_url.trim_end_matches('/');
        let url = format!("{base}/login/oauth/access_token");

        let resp = client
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
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body_text = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body_text, "token exchange"));
        }

        let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let access_token =
            data.get("access_token").and_then(|v| v.as_str()).unwrap_or_default().to_owned();

        if access_token.is_empty() {
            return Err(ProviderError::Auth {
                provider: PROVIDER.to_owned(),
                reason: "no access_token in OAuth response".to_owned(),
            });
        }

        Ok(OAuthTokenResponse {
            access_token,
            token_type: data
                .get("token_type")
                .and_then(|v| v.as_str())
                .unwrap_or("bearer")
                .to_owned(),
            expires_in: data.get("expires_in").and_then(|v| v.as_i64()),
            refresh_token: data.get("refresh_token").and_then(|v| v.as_str()).map(|s| s.to_owned()),
            scope: data.get("scope").and_then(|v| v.as_str()).map(|s| s.to_owned()),
        })
    }

    /// Refresh an expired Gitea access token.
    ///
    /// POSTs to `{base_url}/login/oauth/access_token` with
    /// `grant_type=refresh_token` and the refresh token.
    pub async fn refresh_access_token(
        client: &reqwest::Client,
        base_url: &str,
        client_id: &str,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<OAuthTokenResponse, ProviderError> {
        let base = base_url.trim_end_matches('/');
        let url = format!("{base}/login/oauth/access_token");

        let resp = client
            .post(&url)
            .header("Accept", "application/json")
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("client_id", client_id),
                ("client_secret", client_secret),
            ])
            .send()
            .await
            .map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body_text = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body_text, "token refresh"));
        }

        let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let access_token =
            data.get("access_token").and_then(|v| v.as_str()).unwrap_or_default().to_owned();

        if access_token.is_empty() {
            return Err(ProviderError::Auth {
                provider: PROVIDER.to_owned(),
                reason: "no access_token in refresh response".to_owned(),
            });
        }

        Ok(OAuthTokenResponse {
            access_token,
            token_type: data
                .get("token_type")
                .and_then(|v| v.as_str())
                .unwrap_or("bearer")
                .to_owned(),
            expires_in: data.get("expires_in").and_then(|v| v.as_i64()),
            refresh_token: data.get("refresh_token").and_then(|v| v.as_str()).map(|s| s.to_owned()),
            scope: data.get("scope").and_then(|v| v.as_str()).map(|s| s.to_owned()),
        })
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

/// Minimal percent-encoding for URL query parameters.
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '~' {
            out.push(c);
        } else {
            for byte in c.encode_utf8(&mut [0u8; 4]).as_bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::uninlined_format_args)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // authorize_url
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_authorize_url_basic() {
        let url = GiteaClient::authorize_url(
            "https://gitea.example.com",
            "my_client_id",
            "https://example.com/callback",
        );
        assert!(url.starts_with("https://gitea.example.com/login/oauth/authorize?"));
        assert!(url.contains("client_id=my_client_id"));
        assert!(url.contains("redirect_uri=https"));
        assert!(url.contains("response_type=code"));
    }

    #[test]
    fn gitea_authorize_url_trailing_slash() {
        let url =
            GiteaClient::authorize_url("https://gitea.example.com/", "id", "https://cb.com/cb");
        assert!(url.starts_with("https://gitea.example.com/login/oauth/authorize?"));
    }

    #[test]
    fn gitea_authorize_url_custom_port() {
        let url =
            GiteaClient::authorize_url("https://gitea.example.com:8443", "id", "https://cb.com/cb");
        assert!(url.starts_with("https://gitea.example.com:8443/login/oauth/authorize?"));
    }

    // -----------------------------------------------------------------------
    // OAuthTokenResponse (Serialize / Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_oauth_token_response_roundtrip() {
        let resp = OAuthTokenResponse {
            access_token: "gtok_abc123".to_owned(),
            token_type: "bearer".to_owned(),
            expires_in: Some(7200),
            refresh_token: Some("gref_xyz789".to_owned()),
            scope: Some("repository".to_owned()),
        };
        let json = serde_json::to_value(&resp).expect("serialize OAuthTokenResponse");
        assert_eq!(json["access_token"], "gtok_abc123");
        assert_eq!(json["expires_in"], 7200);
        assert_eq!(json["refresh_token"], "gref_xyz789");

        let deserialized: OAuthTokenResponse =
            serde_json::from_value(json).expect("deserialize OAuthTokenResponse");
        assert_eq!(deserialized.access_token, resp.access_token);
        assert_eq!(deserialized.refresh_token, resp.refresh_token);
    }

    #[test]
    fn gitea_oauth_token_response_minimal() {
        let resp = OAuthTokenResponse {
            access_token: "tok".to_owned(),
            token_type: "bearer".to_owned(),
            expires_in: None,
            refresh_token: None,
            scope: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize minimal OAuthTokenResponse");
        assert_eq!(json["scope"], serde_json::Value::Null);
    }
}
