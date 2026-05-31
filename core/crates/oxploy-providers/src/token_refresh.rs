//! OAuth token refresh logic for all git providers.
//!
//! Maps to:
//! - `dokploy/packages/server/src/utils/providers/gitlab.ts` — `refreshGitlabToken`
//! - `dokploy/packages/server/src/utils/providers/gitea.ts` — `refreshGiteaToken`
//!
//! GitHub uses App-level authentication (no user-level refresh token flow).
//! Bitbucket uses either app-password auth (no refresh) or OAuth2 flow (refreshable).
//! GitLab and Gitea use full OAuth2 with refresh tokens.

#![allow(clippy::missing_errors_doc, clippy::redundant_closure)]

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::{ProviderError, reqwest_to_provider_error};

/// Safety margin in seconds before token expiry before we attempt a refresh.
/// Matches Dokploy's 60-second margin for GitLab and 300-second margin for Gitea.
const EXPIRY_SAFETY_MARGIN_SECS: i64 = 60;

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// OAuth token response returned by all four providers.
///
/// Compatible with GitHub, GitLab, Gitea, and Bitbucket token endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshedToken {
    /// New access token.
    pub access_token: String,
    /// Token type (usually `bearer`).
    pub token_type: Option<String>,
    /// Seconds until the token expires.
    pub expires_in: Option<i64>,
    /// New refresh token (some providers rotate refresh tokens).
    pub refresh_token: Option<String>,
    /// Granted scope(s).
    pub scope: Option<String>,
}

/// Information about a token that may need refreshing.
#[derive(Debug, Clone)]
pub struct TokenState {
    /// Current access token.
    pub access_token: Option<String>,
    /// Current refresh token.
    pub refresh_token: Option<String>,
    /// Token expiration as Unix epoch seconds.
    pub expires_at: Option<i64>,
}

impl TokenState {
    /// Check if the token is expired or will expire within the safety margin.
    ///
    /// Returns `true` if the token needs to be refreshed (expired or within
    /// the safety margin), or if no expiration time is known.
    pub fn needs_refresh(&self) -> bool {
        match self.expires_at {
            Some(expires_at) => {
                let now = epoch_secs();
                now + EXPIRY_SAFETY_MARGIN_SECS >= expires_at
            }
            None => {
                // If we don't know the expiry, only refresh if we have a
                // refresh token but no access token.
                self.access_token.is_none() && self.refresh_token.is_some()
            }
        }
    }
}

/// Result of a refresh attempt.
#[derive(Debug, Clone)]
pub enum RefreshOutcome {
    /// Token was still valid; no refresh needed.
    StillValid {
        /// Current access token.
        access_token: String,
    },
    /// Token was refreshed successfully.
    Refreshed(RefreshedToken),
}

// ---------------------------------------------------------------------------
// GitLab token refresh
// ---------------------------------------------------------------------------

/// Refresh a GitLab OAuth access token.
///
/// POSTs to `{base_url}/oauth/token` with `grant_type=refresh_token`.
/// If the token has not expired yet, returns `Ok(RefreshOutcome::StillValid)`.
///
/// Maps to: `dokploy/packages/server/src/utils/providers/gitlab.ts::refreshGitlabToken`
#[instrument(skip_all, fields(provider = "gitlab"))]
pub async fn refresh_gitlab_token(
    client: &reqwest::Client,
    base_url: &str,
    application_id: &str,
    secret: &str,
    state: &TokenState,
) -> Result<RefreshOutcome, ProviderError> {
    // If token is still valid, no refresh needed.
    if !state.needs_refresh() {
        if let Some(ref access_token) = state.access_token {
            tracing::debug!("gitlab token still valid, skipping refresh");
            return Ok(RefreshOutcome::StillValid { access_token: access_token.clone() });
        }
    }

    let refresh_token = state.refresh_token.as_deref().ok_or_else(|| ProviderError::Auth {
        provider: "gitlab".to_owned(),
        reason: "no refresh_token available for GitLab token refresh".to_owned(),
    })?;

    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/oauth/token");

    let resp = client
        .post(&url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", application_id),
            ("client_secret", secret),
        ])
        .send()
        .await
        .map_err(|e| reqwest_to_provider_error("gitlab", e))?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(classify_status("gitlab", status, &body_text, "token refresh"));
    }

    let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
        provider: "gitlab".to_owned(),
        reason: e.to_string(),
    })?;

    let access_token = data
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();

    if access_token.is_empty() {
        return Err(ProviderError::Auth {
            provider: "gitlab".to_owned(),
            reason: "no access_token in GitLab refresh response".to_owned(),
        });
    }

    let expires_in = data.get("expires_in").and_then(|v| v.as_i64());

    Ok(RefreshOutcome::Refreshed(RefreshedToken {
        access_token,
        token_type: data.get("token_type").and_then(|v| v.as_str()).map(|s| s.to_owned()),
        expires_in,
        refresh_token: data
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .map(|s| s.to_owned()),
        scope: data.get("scope").and_then(|v| v.as_str()).map(|s| s.to_owned()),
    }))
}

// ---------------------------------------------------------------------------
// Gitea token refresh
// ---------------------------------------------------------------------------

/// Refresh a Gitea OAuth access token.
///
/// POSTs to `{base_url}/login/oauth/access_token` with `grant_type=refresh_token`.
/// Uses a 5-minute (300-second) safety margin, matching Dokploy's implementation.
///
/// Maps to: `dokploy/packages/server/src/utils/providers/gitea.ts::refreshGiteaToken`
#[instrument(skip_all, fields(provider = "gitea"))]
pub async fn refresh_gitea_token(
    client: &reqwest::Client,
    base_url: &str,
    client_id: &str,
    client_secret: &str,
    state: &TokenState,
) -> Result<RefreshOutcome, ProviderError> {
    // Gitea uses a 5-minute (300-second) buffer.
    let gitea_margin = 300;
    let needs_refresh = match state.expires_at {
        Some(expires_at) => epoch_secs() + gitea_margin >= expires_at,
        None => state.access_token.is_none() && state.refresh_token.is_some(),
    };

    if !needs_refresh {
        if let Some(ref access_token) = state.access_token {
            tracing::debug!("gitea token still valid, skipping refresh");
            return Ok(RefreshOutcome::StillValid { access_token: access_token.clone() });
        }
    }

    // Need client_id, client_secret, and refresh_token for Gitea refresh.
    let refresh_token = state.refresh_token.as_deref().ok_or_else(|| ProviderError::Auth {
        provider: "gitea".to_owned(),
        reason: "no refresh_token available for Gitea token refresh".to_owned(),
    })?;

    // Delegate to the existing GiteaClient::refresh_access_token implementation.
    let result = crate::gitea::GiteaClient::refresh_access_token(
        client,
        base_url,
        client_id,
        client_secret,
        refresh_token,
    )
    .await?;

    Ok(RefreshOutcome::Refreshed(RefreshedToken {
        access_token: result.access_token,
        token_type: Some(result.token_type),
        expires_in: result.expires_in,
        refresh_token: result.refresh_token,
        scope: result.scope,
    }))
}

// ---------------------------------------------------------------------------
// GitHub token refresh
// ---------------------------------------------------------------------------

/// Refresh a GitHub OAuth access token (user-to-server token).
///
/// GitHub user-to-server tokens expire after 8 hours and can be refreshed.
/// GitHub App installation tokens (server-to-server) are short-lived and
/// obtained via the App's private key; they do not use a refresh_token flow.
///
/// This function handles the user-to-server OAuth flow only.
/// POSTs to `https://github.com/login/oauth/access_token` with
/// `grant_type=refresh_token`.
///
/// Maps to: GitHub OAuth Apps token rotation
/// (Dokploy's GitHub provider uses App auth, not OAuth user tokens, so there
/// is no direct Dokploy equivalent. This covers the user-to-server case.)
#[instrument(skip_all, fields(provider = "github"))]
pub async fn refresh_github_token(
    client: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    state: &TokenState,
) -> Result<RefreshOutcome, ProviderError> {
    if !state.needs_refresh() {
        if let Some(ref access_token) = state.access_token {
            tracing::debug!("github token still valid, skipping refresh");
            return Ok(RefreshOutcome::StillValid { access_token: access_token.clone() });
        }
    }

    let refresh_token = state.refresh_token.as_deref().ok_or_else(|| ProviderError::Auth {
        provider: "github".to_owned(),
        reason: "no refresh_token available for GitHub token refresh".to_owned(),
    })?;

    let url = "https://github.com/login/oauth/access_token";

    let body = serde_json::json!({
        "client_id": client_id,
        "client_secret": client_secret,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
    });

    let resp = client
        .post(url)
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| reqwest_to_provider_error("github", e))?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(classify_status("github", status, &body_text, "token refresh"));
    }

    let data: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
        provider: "github".to_owned(),
        reason: e.to_string(),
    })?;

    // GitHub may return an error in the JSON body even with 200 status.
    if let Some(err) = data.get("error").and_then(|v| v.as_str()) {
        return Err(ProviderError::Auth {
            provider: "github".to_owned(),
            reason: format!("GitHub token refresh error: {err}"),
        });
    }

    let access_token = data
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();

    if access_token.is_empty() {
        return Err(ProviderError::Auth {
            provider: "github".to_owned(),
            reason: "no access_token in GitHub refresh response".to_owned(),
        });
    }

    Ok(RefreshOutcome::Refreshed(RefreshedToken {
        access_token,
        token_type: data.get("token_type").and_then(|v| v.as_str()).map(|s| s.to_owned()),
        expires_in: data.get("expires_in").and_then(|v| v.as_i64()),
        refresh_token: data
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .map(|s| s.to_owned()),
        scope: data.get("scope").and_then(|v| v.as_str()).map(|s| s.to_owned()),
    }))
}

// ---------------------------------------------------------------------------
// Bitbucket token refresh
// ---------------------------------------------------------------------------

/// Refresh a Bitbucket OAuth access token.
///
/// POSTs to `https://bitbucket.org/site/oauth2/access_token` with
/// `grant_type=refresh_token` and HTTP Basic auth (`client_id:client_secret`).
///
/// Maps to: Bitbucket OAuth2 token refresh
/// (Dokploy's Bitbucket provider uses app passwords, not OAuth2 refresh.
/// This covers the OAuth2 flow case.)
#[instrument(skip_all, fields(provider = "bitbucket"))]
pub async fn refresh_bitbucket_token(
    client: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    state: &TokenState,
) -> Result<RefreshOutcome, ProviderError> {
    if !state.needs_refresh() {
        if let Some(ref access_token) = state.access_token {
            tracing::debug!("bitbucket token still valid, skipping refresh");
            return Ok(RefreshOutcome::StillValid { access_token: access_token.clone() });
        }
    }

    // Delegate to the existing BitbucketClient::refresh_access_token implementation.
    let refresh_token = state.refresh_token.as_deref().ok_or_else(|| ProviderError::Auth {
        provider: "bitbucket".to_owned(),
        reason: "no refresh_token available for Bitbucket token refresh".to_owned(),
    })?;

    let result = crate::bitbucket::BitbucketClient::refresh_access_token(
        client,
        client_id,
        client_secret,
        refresh_token,
    )
    .await?;

    Ok(RefreshOutcome::Refreshed(RefreshedToken {
        access_token: result.access_token,
        token_type: Some(result.token_type),
        expires_in: result.expires_in,
        refresh_token: result.refresh_token,
        scope: result.scope,
    }))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Current time as Unix epoch seconds.
pub fn epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Compute the new `expires_at` from `expires_in` seconds from now.
pub fn compute_expires_at(expires_in: Option<i64>) -> Option<i64> {
    expires_in.map(|secs| epoch_secs() + secs)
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::uninlined_format_args)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // TokenState::needs_refresh
    // -----------------------------------------------------------------------

    #[test]
    fn token_state_needs_refresh_when_expired() {
        let state = TokenState {
            access_token: Some("old_token".to_owned()),
            refresh_token: Some("refresh".to_owned()),
            expires_at: Some(epoch_secs() - 10), // expired 10 seconds ago
        };
        assert!(state.needs_refresh());
    }

    #[test]
    fn token_state_needs_refresh_within_margin() {
        // Token expires in 30 seconds, within the 60-second margin.
        let state = TokenState {
            access_token: Some("old_token".to_owned()),
            refresh_token: Some("refresh".to_owned()),
            expires_at: Some(epoch_secs() + 30),
        };
        assert!(state.needs_refresh());
    }

    #[test]
    fn token_state_still_valid_when_far_from_expiry() {
        // Token expires in 1 hour, well outside the margin.
        let state = TokenState {
            access_token: Some("good_token".to_owned()),
            refresh_token: Some("refresh".to_owned()),
            expires_at: Some(epoch_secs() + 3600),
        };
        assert!(!state.needs_refresh());
    }

    #[test]
    fn token_state_needs_refresh_no_expiry_no_access() {
        // No expiry, no access token, has refresh token.
        let state = TokenState {
            access_token: None,
            refresh_token: Some("refresh".to_owned()),
            expires_at: None,
        };
        assert!(state.needs_refresh());
    }

    #[test]
    fn token_state_no_refresh_no_expiry_has_access() {
        // No expiry, has access token, has refresh token.
        let state = TokenState {
            access_token: Some("access".to_owned()),
            refresh_token: Some("refresh".to_owned()),
            expires_at: None,
        };
        // No expiry and has access token: don't refresh (we don't know when it expires,
        // but we have a working access token).
        assert!(!state.needs_refresh());
    }

    // -----------------------------------------------------------------------
    // RefreshedToken round-trip
    // -----------------------------------------------------------------------

    #[test]
    fn refreshed_token_roundtrip() {
        let token = RefreshedToken {
            access_token: "ghu_new123".to_owned(),
            token_type: Some("bearer".to_owned()),
            expires_in: Some(28800),
            refresh_token: Some("ghr_refresh456".to_owned()),
            scope: Some("repo,user".to_owned()),
        };
        let json = serde_json::to_value(&token).expect("serialize");
        assert_eq!(json["access_token"], "ghu_new123");
        assert_eq!(json["expires_in"], 28800);
        assert_eq!(json["refresh_token"], "ghr_refresh456");

        let deserialized: RefreshedToken =
            serde_json::from_value(json).expect("deserialize");
        assert_eq!(deserialized.access_token, token.access_token);
        assert_eq!(deserialized.expires_in, token.expires_in);
        assert_eq!(deserialized.refresh_token, token.refresh_token);
    }

    #[test]
    fn refreshed_token_minimal() {
        let token = RefreshedToken {
            access_token: "tok".to_owned(),
            token_type: None,
            expires_in: None,
            refresh_token: None,
            scope: None,
        };
        let json = serde_json::to_value(&token).expect("serialize minimal");
        assert_eq!(json["access_token"], "tok");
        assert_eq!(json["token_type"], serde_json::Value::Null);
        assert_eq!(json["expires_in"], serde_json::Value::Null);
        assert_eq!(json["refresh_token"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // RefreshOutcome
    // -----------------------------------------------------------------------

    #[test]
    fn refresh_outcome_still_valid() {
        let outcome = RefreshOutcome::StillValid {
            access_token: "valid_token".to_owned(),
        };
        match outcome {
            RefreshOutcome::StillValid { access_token } => {
                assert_eq!(access_token, "valid_token");
            }
            RefreshOutcome::Refreshed(_) => panic!("expected StillValid"),
        }
    }

    #[test]
    fn refresh_outcome_refreshed() {
        let outcome = RefreshOutcome::Refreshed(RefreshedToken {
            access_token: "new_token".to_owned(),
            token_type: Some("bearer".to_owned()),
            expires_in: Some(7200),
            refresh_token: Some("new_refresh".to_owned()),
            scope: None,
        });
        match outcome {
            RefreshOutcome::Refreshed(token) => {
                assert_eq!(token.access_token, "new_token");
                assert_eq!(token.expires_in, Some(7200));
                assert_eq!(token.refresh_token, Some("new_refresh".to_owned()));
            }
            RefreshOutcome::StillValid { .. } => panic!("expected Refreshed"),
        }
    }

    // -----------------------------------------------------------------------
    // compute_expires_at
    // -----------------------------------------------------------------------

    #[test]
    fn compute_expires_at_some() {
        let before = epoch_secs();
        let result = compute_expires_at(Some(3600));
        let after = epoch_secs();
        assert!(result.unwrap() >= before + 3600);
        assert!(result.unwrap() <= after + 3600);
    }

    #[test]
    fn compute_expires_at_none() {
        assert!(compute_expires_at(None).is_none());
    }

    // -----------------------------------------------------------------------
    // epoch_secs
    // -----------------------------------------------------------------------

    #[test]
    fn epoch_secs_monotonic() {
        let t1 = epoch_secs();
        let t2 = epoch_secs();
        assert!(t2 >= t1, "epoch_secs should be monotonically non-decreasing");
    }

    // -----------------------------------------------------------------------
    // classify_status
    // -----------------------------------------------------------------------

    #[test]
    fn classify_status_401_is_auth_error() {
        let err = classify_status("gitlab", 401, "bad token", "refresh");
        assert!(matches!(err, ProviderError::Auth { .. }));
    }

    #[test]
    fn classify_status_404_is_not_found() {
        let err = classify_status("gitea", 404, "not found", "token");
        assert!(matches!(err, ProviderError::NotFound { .. }));
    }

    #[test]
    fn classify_status_429_is_rate_limit() {
        let err = classify_status("github", 429, "slow down", "refresh");
        assert!(matches!(err, ProviderError::RateLimit { .. }));
    }

    #[test]
    fn classify_status_500_is_api_error() {
        let err = classify_status("bitbucket", 500, "internal error", "refresh");
        assert!(matches!(err, ProviderError::Api { status: 500, .. }));
    }
}
