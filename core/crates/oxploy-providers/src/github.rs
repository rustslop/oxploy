//! GitHub API client.

#![allow(clippy::map_unwrap_or)]

use octocrab::Octocrab;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ProviderError;
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};

// ---------------------------------------------------------------------------
// Data types returned by the GitHub API
// ---------------------------------------------------------------------------

/// Information about a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// Default branch name.
    pub default_branch: String,
    /// Repository description.
    pub description: Option<String>,
    /// URL to clone over HTTPS.
    pub clone_url: String,
    /// URL to clone over SSH.
    pub ssh_url: String,
}

/// A branch in a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// SHA of the tip commit.
    pub commit_sha: String,
}

/// A deployment on a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Deployment ID.
    pub id: i64,
    /// The ref (branch/tag/sha) the deployment targets.
    pub r#ref: String,
    /// Environment (e.g. `production`).
    pub environment: String,
    /// Description.
    pub description: Option<String>,
    /// SHA of the commit.
    pub sha: String,
    /// Creator login.
    pub creator: String,
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// GitHub API client backed by [octocrab].
#[derive(Debug)]
pub struct GitHubClient {
    inner: Octocrab,
}

impl GitHubClient {
    /// Create a new GitHub client authenticated with a personal access token.
    pub fn new(token: &str) -> Result<Self, ProviderError> {
        let inner = Octocrab::builder().personal_token(token.to_owned()).build().map_err(|e| {
            ProviderError::Auth { provider: "github".to_owned(), reason: e.to_string() }
        })?;
        Ok(Self { inner })
    }

    /// Create a GitHub App client (notifications-git task 5).
    ///
    /// Authenticates as the GitHub App itself (JWT RS256 signed with the app's
    /// private key). App-level clients can list installations and mint
    /// per-installation clients via [`Self::installation`].
    ///
    /// `private_key_pem` is the PEM body stored on the `github` entity
    /// (`github_private_key`).
    pub fn new_app(app_id: i64, private_key_pem: &str) -> Result<Self, ProviderError> {
        let key =
            jsonwebtoken::EncodingKey::from_rsa_pem(private_key_pem.as_bytes()).map_err(|e| {
                ProviderError::Auth {
                    provider: "github".to_owned(),
                    reason: format!("invalid GitHub App private key: {e}"),
                }
            })?;
        let inner = Octocrab::builder()
            .app(octocrab::models::AppId(app_id.unsigned_abs()), key)
            .build()
            .map_err(|e| ProviderError::Auth {
                provider: "github".to_owned(),
                reason: e.to_string(),
            })?;
        Ok(Self { inner })
    }

    /// Return a client authenticated as the given installation (task 5).
    ///
    /// octocrab mints and caches the installation token
    /// (`POST /app/installations/{id}/access_tokens`) on each request.
    pub fn installation(&self, installation_id: u64) -> Result<Self, ProviderError> {
        let inner = self
            .inner
            .installation(octocrab::models::InstallationId(installation_id))
            .map_err(|e| map_octo_err("github", &e))?;
        Ok(Self { inner })
    }

    /// List repositories visible to the authenticated identity (task 4).
    ///
    /// With a PAT this lists the user's repositories; with an installation
    /// token it lists the repositories the installation can access — the
    /// parity equivalent of dokploy `utils/providers/github.ts`
    /// `getUserRepositories`.
    #[instrument(skip_all)]
    pub async fn list_repositories(&self, per_page: u32) -> Result<Vec<RepoInfo>, ProviderError> {
        let url = format!("/user/repos?per_page={per_page}&sort=updated");
        let repos: Vec<serde_json::Value> =
            self.inner.get(url, None::<&()>).await.map_err(|e| map_octo_err("github", &e))?;

        Ok(repos
            .into_iter()
            .map(|r| RepoInfo {
                full_name: r
                    .get("full_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                private: r.get("private").and_then(|v| v.as_bool()).unwrap_or(false),
                default_branch: r
                    .get("default_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main")
                    .to_owned(),
                description: r.get("description").and_then(|v| v.as_str()).map(str::to_owned),
                clone_url: r
                    .get("clone_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                ssh_url: r.get("ssh_url").and_then(|v| v.as_str()).unwrap_or_default().to_owned(),
            })
            .collect())
    }

    /// Post a comment on an issue or pull request (task 6 preview comments).
    #[instrument(skip_all)]
    pub async fn post_issue_comment(
        &self,
        owner: &str,
        repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), ProviderError> {
        let url = format!("/repos/{owner}/{repo}/issues/{issue_number}/comments");
        let payload = serde_json::json!({ "body": body });
        let _: serde_json::Value =
            self.inner.post(url, Some(&payload)).await.map_err(|e| map_octo_err("github", &e))?;
        Ok(())
    }

    /// Get information about a repository.
    #[instrument(skip_all)]
    pub async fn get_repo(&self, owner: &str, repo: &str) -> Result<RepoInfo, ProviderError> {
        let repo_handler = self.inner.repos(owner, repo);
        let r = repo_handler.get().await.map_err(|e| map_octo_err("github", &e))?;

        Ok(RepoInfo {
            full_name: r.full_name.clone().unwrap_or_else(|| format!("{owner}/{repo}")),
            private: r.private.unwrap_or(false),
            default_branch: r.default_branch.clone().unwrap_or_else(|| "main".to_owned()),
            description: r.description.clone(),
            clone_url: r
                .clone_url
                .as_ref()
                .map(|u| u.to_string())
                .unwrap_or_else(|| format!("https://github.com/{owner}/{repo}.git")),
            ssh_url: r.ssh_url.unwrap_or_else(|| format!("git@github.com:{owner}/{repo}.git")),
        })
    }

    /// List branches of a repository.
    #[instrument(skip_all)]
    pub async fn list_branches(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<Branch>, ProviderError> {
        let branches = self
            .inner
            .repos(owner, repo)
            .list_branches()
            .send()
            .await
            .map_err(|e| map_octo_err("github", &e))?;

        let result: Vec<Branch> = branches
            .into_iter()
            .map(|b| {
                let sha = b.commit.sha.clone();
                Branch { name: b.name, commit_sha: sha }
            })
            .collect();

        Ok(result)
    }

    /// Get a specific branch of a repository.
    #[instrument(skip_all)]
    pub async fn get_branch(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Result<Branch, ProviderError> {
        let url = format!("/repos/{owner}/{repo}/branches/{branch}");
        let b: octocrab::models::repos::Branch =
            self.inner.get(url, None::<&()>).await.map_err(|e| map_octo_err("github", &e))?;

        let sha = b.commit.sha.clone();

        Ok(Branch { name: b.name, commit_sha: sha })
    }

    /// List deployments of a repository.
    #[instrument(skip_all)]
    pub async fn list_deployments(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<Deployment>, ProviderError> {
        // octocrab doesn't have a first-class deployments API, use raw request
        let url = format!("/repos/{owner}/{repo}/deployments");
        let response: Vec<serde_json::Value> =
            self.inner.get(url, None::<&()>).await.map_err(|e| map_octo_err("github", &e))?;

        let deployments = response
            .into_iter()
            .filter_map(|v| {
                let id = v.get("id")?.as_i64()?;
                let r#ref = v.get("ref")?.as_str()?.to_owned();
                let environment = v
                    .get("environment")
                    .and_then(|e| e.as_str())
                    .unwrap_or("production")
                    .to_owned();
                let description =
                    v.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned());
                let sha = v.get("sha").and_then(|s| s.as_str()).unwrap_or_default().to_owned();
                let creator = v
                    .get("creator")
                    .and_then(|c| c.get("login"))
                    .and_then(|l| l.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Some(Deployment { id, r#ref, environment, description, sha, creator })
            })
            .collect();

        Ok(deployments)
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
        let body = serde_json::json!({
            "name": "web",
            "config": {
                "url": url,
                "content_type": "json",
            },
            "events": events,
            "active": true,
        });

        let response: serde_json::Value = self
            .inner
            .post(format!("/repos/{owner}/{repo}/hooks"), Some(&body))
            .await
            .map_err(|e| map_octo_err("github", &e))?;

        let id = response.get("id").and_then(|v| v.as_i64()).unwrap_or(0);

        Ok(Webhook { id, url: url.to_owned(), events: events.to_vec() })
    }

    /// Delete a webhook from a repository.
    #[instrument(skip_all)]
    pub async fn delete_webhook(
        &self,
        owner: &str,
        repo: &str,
        hook_id: i64,
    ) -> Result<(), ProviderError> {
        let url = format!("https://api.github.com/repos/{owner}/{repo}/hooks/{hook_id}");
        let response =
            self.inner._delete(&url, None::<&()>).await.map_err(|e| map_octo_err("github", &e))?;
        octocrab::map_github_error(response).await.map_err(|e| map_octo_err("github", &e))?;

        Ok(())
    }

    /// Parse an incoming GitHub webhook payload.
    ///
    /// Verifies the `X-Hub-Signature-256` header when `secret` is `Some`.
    pub fn parse_webhook_payload(
        headers: &reqwest::header::HeaderMap,
        body: &[u8],
        secret: Option<&str>,
    ) -> Result<WebhookEvent, ProviderError> {
        if let Some(secret) = secret {
            verify_github_signature(headers, body, secret)?;
        }

        let body_str = std::str::from_utf8(body).map_err(|e| ProviderError::Parse {
            provider: "github".to_owned(),
            reason: e.to_string(),
        })?;

        let value: serde_json::Value = serde_json::from_str(body_str).map_err(|e| {
            ProviderError::Parse { provider: "github".to_owned(), reason: e.to_string() }
        })?;

        let event_type =
            crate::webhook::header_value_str(headers, "x-github-event").unwrap_or_default();

        let (kind, r#ref, commit_sha) = match event_type.as_str() {
            "push" => {
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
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
            "create" => {
                let ref_type = value.get("ref_type").and_then(|v| v.as_str()).unwrap_or("");
                if ref_type == "tag" {
                    let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    let sha = value.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    (WebhookEventKind::Tag, r, sha)
                } else {
                    let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    let sha = value.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    (WebhookEventKind::Push, r, sha)
                }
            }
            "deployment" => {
                let deployment = value.get("deployment").unwrap_or(&value);
                let r = deployment.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = deployment.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Deployment, r, sha)
            }
            other => {
                tracing::debug!(event_type = other, "unhandled GitHub webhook event type");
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
            provider: GitProvider::Github,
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

fn map_octo_err(provider: &str, err: &octocrab::Error) -> ProviderError {
    let msg = err.to_string();
    if msg.contains("401") || msg.contains("403") {
        ProviderError::Auth { provider: provider.to_owned(), reason: msg }
    } else if msg.contains("404") {
        ProviderError::NotFound { provider: provider.to_owned(), resource: msg }
    } else if msg.contains("rate limit") || msg.contains("429") {
        ProviderError::RateLimit { provider: provider.to_owned(), details: msg }
    } else {
        ProviderError::Api { provider: provider.to_owned(), status: 0, message: msg }
    }
}

fn verify_github_signature(
    headers: &reqwest::header::HeaderMap,
    body: &[u8],
    secret: &str,
) -> Result<(), ProviderError> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let signature =
        crate::webhook::header_value_str(headers, "x-hub-signature-256").ok_or_else(|| {
            ProviderError::InvalidSignature {
                provider: "github".to_owned(),
                reason: "missing X-Hub-Signature-256 header".to_owned(),
            }
        })?;

    let expected =
        signature.strip_prefix("sha256=").ok_or_else(|| ProviderError::InvalidSignature {
            provider: "github".to_owned(),
            reason: "invalid signature prefix".to_owned(),
        })?;

    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| ProviderError::Auth {
            provider: "github".to_owned(),
            reason: format!("failed to create HMAC: {e}"),
        })?;

    mac.update(body);

    let result = mac.finalize();
    let computed = hex::encode(result.into_bytes());

    if computed == expected {
        Ok(())
    } else {
        Err(ProviderError::InvalidSignature {
            provider: "github".to_owned(),
            reason: "signature mismatch".to_owned(),
        })
    }
}

// ---------------------------------------------------------------------------
// Installation access token
// ---------------------------------------------------------------------------

/// Mint an installation access token of a GitHub App, which lets git push to
/// the repositories the installation can reach.
///
/// The token is asked for with a request signed as the App itself, and lives
/// for the hour GitHub gives it. `private_key_pem` is the PEM body stored on
/// the `github` entity.
#[instrument(skip_all, fields(app_id, installation_id))]
pub async fn installation_access_token(
    app_id: i64,
    private_key_pem: &str,
    installation_id: u64,
) -> Result<String, ProviderError> {
    #[derive(Serialize)]
    struct AppJwt {
        iat: u64,
        exp: u64,
        iss: String,
    }

    #[derive(Deserialize)]
    struct Token {
        token: String,
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let claims = AppJwt { iat: now, exp: now.saturating_add(600), iss: app_id.to_string() };
    let signed = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_rsa_pem(private_key_pem.as_bytes()).map_err(|e| {
            ProviderError::Auth {
                provider: "github".to_owned(),
                reason: format!("invalid GitHub App private key: {e}"),
            }
        })?,
    )
    .map_err(|e| ProviderError::Auth { provider: "github".to_owned(), reason: e.to_string() })?;

    let url = format!("https://api.github.com/app/installations/{installation_id}/access_tokens");
    let response = reqwest::Client::new()
        .post(&url)
        .bearer_auth(signed)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, "oxploy")
        .send()
        .await
        .map_err(|e| crate::error::reqwest_to_provider_error("github", e))?;
    let status = response.status().as_u16();
    let body =
        response.text().await.map_err(|e| crate::error::reqwest_to_provider_error("github", e))?;
    if !(200..300).contains(&status) {
        return Err(ProviderError::Api { provider: "github".to_owned(), status, message: body });
    }
    let token: Token = serde_json::from_str(&body).map_err(|e| ProviderError::Parse {
        provider: "github".to_owned(),
        reason: e.to_string(),
    })?;
    Ok(token.token)
}
