//! Bitbucket API client.

#![allow(
    clippy::missing_errors_doc,
    clippy::redundant_closure,
    clippy::match_same_arms,
    clippy::unused_async
)]

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::{ProviderError, reqwest_to_provider_error};
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};

const PROVIDER: &str = "bitbucket";
const BITBUCKET_API: &str = "https://api.bitbucket.org/2.0";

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

/// Bitbucket API client.
#[derive(Debug, Clone)]
pub struct BitbucketClient {
    /// Bitbucket username.
    pub username: String,
    /// App password.
    pub app_password: String,
    /// HTTP client.
    client: reqwest::Client,
}

impl BitbucketClient {
    /// Create a new Bitbucket client authenticated with username + app password.
    pub fn new(username: &str, app_password: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self { username: username.to_owned(), app_password: app_password.to_owned(), client }
    }

    fn auth_header(&self) -> String {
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

        let clone_links = v
            .get("links")
            .and_then(|l| l.get("clone"))
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let name = item.get("name")?.as_str()?.to_owned();
                        let href = item.get("href")?.as_str()?.to_owned();
                        Some(CloneLink { name, href })
                    })
                    .collect()
            })
            .unwrap_or_default();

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
            url.push_str(&format!("&workspace={ws}"));
        }
        if let Some(p) = page {
            url.push_str(&format!("&page={p}"));
        }
        if let Some(pl) = pagelen {
            url.push_str(&format!("&pagelen={pl}"));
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
                    .map(|arr| {
                        arr.iter()
                            .map(|link| {
                                let name =
                                    link.get("name").and_then(|n| n.as_str()).unwrap_or_default();
                                let href =
                                    link.get("href").and_then(|h| h.as_str()).unwrap_or_default();
                                CloneLink { name: name.to_owned(), href: href.to_owned() }
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                RepoInfo { full_name, private, main_branch, description, clone_links }
            })
            .collect();

        Ok(repos)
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

    /// Build the OAuth 2.0 authorization URL for Bitbucket.
    ///
    /// Returns the full URL the user should be redirected to:
    /// `https://bitbucket.org/site/oauth2/authorize?client_id=...&redirect_uri=...&response_type=code&scope=...`
    pub fn authorize_url(client_id: &str, redirect_uri: &str, scopes: &[&str]) -> String {
        let scope = scopes.join(" ");
        format!(
            "https://bitbucket.org/site/oauth2/authorize?client_id={}&redirect_uri={}&response_type=code&scope={}",
            percent_encode(client_id),
            percent_encode(redirect_uri),
            percent_encode(&scope),
        )
    }

    /// Exchange an OAuth authorization code for an access token.
    ///
    /// POSTs to `https://bitbucket.org/site/oauth2/access_token` using HTTP
    /// Basic authentication with `client_id:client_secret`.
    pub async fn exchange_code(
        client: &reqwest::Client,
        client_id: &str,
        client_secret: &str,
        code: &str,
        redirect_uri: &str,
    ) -> Result<OAuthTokenResponse, ProviderError> {
        let url = "https://bitbucket.org/site/oauth2/access_token";

        let credentials = format!("{client_id}:{client_secret}");
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, credentials);
        let auth_header = format!("Basic {encoded}");

        let resp = client
            .post(url)
            .header("Authorization", auth_header)
            .header("Accept", "application/json")
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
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

    /// Refresh an expired Bitbucket access token.
    ///
    /// POSTs to `https://bitbucket.org/site/oauth2/access_token` with
    /// `grant_type=refresh_token` and Basic auth.
    pub async fn refresh_access_token(
        client: &reqwest::Client,
        client_id: &str,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<OAuthTokenResponse, ProviderError> {
        let url = "https://bitbucket.org/site/oauth2/access_token";

        let credentials = format!("{client_id}:{client_secret}");
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, credentials);
        let auth_header = format!("Basic {encoded}");

        let resp = client
            .post(url)
            .header("Authorization", auth_header)
            .header("Accept", "application/json")
            .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh_token)])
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
    fn bitbucket_authorize_url_basic() {
        let url = BitbucketClient::authorize_url(
            "my_client_id",
            "https://example.com/callback",
            &["repository", "webhook"],
        );
        assert!(url.starts_with("https://bitbucket.org/site/oauth2/authorize?"));
        assert!(url.contains("client_id=my_client_id"));
        assert!(url.contains("redirect_uri=https"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("scope=repository"));
    }

    #[test]
    fn bitbucket_authorize_url_no_scopes() {
        let url = BitbucketClient::authorize_url("id", "https://cb.com/cb", &[]);
        assert!(url.contains("client_id=id"));
        assert!(url.contains("scope="));
    }

    #[test]
    fn bitbucket_authorize_url_single_scope() {
        let url = BitbucketClient::authorize_url("id", "https://cb.com/cb", &["repo"]);
        assert!(url.contains("scope=repo"));
    }

    // -----------------------------------------------------------------------
    // OAuthTokenResponse (Serialize / Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_oauth_token_response_roundtrip() {
        let resp = OAuthTokenResponse {
            access_token: "bb_token_123".to_owned(),
            token_type: "bearer".to_owned(),
            expires_in: Some(3600),
            refresh_token: Some("bb_refresh_456".to_owned()),
            scope: Some("repository webhook".to_owned()),
        };
        let json = serde_json::to_value(&resp).expect("serialize OAuthTokenResponse");
        assert_eq!(json["access_token"], "bb_token_123");
        assert_eq!(json["expires_in"], 3600);
        assert_eq!(json["refresh_token"], "bb_refresh_456");

        let deserialized: OAuthTokenResponse =
            serde_json::from_value(json).expect("deserialize OAuthTokenResponse");
        assert_eq!(deserialized.access_token, resp.access_token);
        assert_eq!(deserialized.refresh_token, resp.refresh_token);
    }

    #[test]
    fn bitbucket_oauth_token_response_minimal() {
        let resp = OAuthTokenResponse {
            access_token: "tok".to_owned(),
            token_type: "bearer".to_owned(),
            expires_in: None,
            refresh_token: None,
            scope: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize minimal OAuthTokenResponse");
        assert_eq!(json["refresh_token"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // percent_encode
    // -----------------------------------------------------------------------

    #[test]
    fn percent_encode_safe_chars() {
        assert_eq!(percent_encode("abc123-_.~"), "abc123-_.~");
    }

    #[test]
    fn percent_encode_space() {
        let encoded = percent_encode("hello world");
        assert_eq!(encoded, "hello%20world");
    }
}
