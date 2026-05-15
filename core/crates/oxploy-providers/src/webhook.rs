//! Shared webhook types and parsing utilities.

#![allow(clippy::missing_errors_doc, clippy::redundant_closure)]

use serde::{Deserialize, Serialize};

use crate::error::ProviderError;

/// Identifies the git provider that sent a webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitProvider {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Gitea.
    Gitea,
    /// Bitbucket.
    Bitbucket,
}

impl std::fmt::Display for GitProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Github => write!(f, "github"),
            Self::Gitlab => write!(f, "gitlab"),
            Self::Gitea => write!(f, "gitea"),
            Self::Bitbucket => write!(f, "bitbucket"),
        }
    }
}

impl GitProvider {
    /// Detect the git provider from incoming webhook headers.
    pub fn from_headers(headers: &reqwest::header::HeaderMap) -> Result<Self, ProviderError> {
        if headers.contains_key("x-github-event") || headers.contains_key("x-github-delivery") {
            return Ok(Self::Github);
        }
        if headers.contains_key("x-gitlab-event") || headers.contains_key("x-gitlab-token") {
            return Ok(Self::Gitlab);
        }
        if headers.contains_key("x-gitea-event") || headers.contains_key("x-gogs-event") {
            return Ok(Self::Gitea);
        }
        if headers.contains_key("x-event-key") {
            return Ok(Self::Bitbucket);
        }
        Err(ProviderError::InvalidSignature {
            provider: "unknown".to_owned(),
            reason: "no recognised webhook signature headers found".to_owned(),
        })
    }
}

/// The kind of webhook event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WebhookEventKind {
    /// A push to one or more refs.
    Push,
    /// A pull/merge request was opened, updated, or merged.
    PullRequest,
    /// A tag was created or deleted.
    Tag,
    /// A deployment was created (GitHub-specific).
    Deployment,
}

/// A parsed webhook event payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEvent {
    /// Which provider sent this event.
    pub provider: GitProvider,
    /// The kind of event.
    pub kind: WebhookEventKind,
    /// The repository full name (e.g. `owner/repo`).
    pub repository: String,
    /// The ref that was pushed / targeted (branch or tag).
    pub r#ref: Option<String>,
    /// The commit SHA, if available.
    pub commit_sha: Option<String>,
    /// Raw JSON body for further processing.
    pub raw_body: serde_json::Value,
}

/// A webhook configuration record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Webhook {
    /// Provider-specific webhook ID.
    pub id: i64,
    /// The URL the webhook delivers to.
    pub url: String,
    /// The events the webhook is subscribed to.
    pub events: Vec<String>,
}

pub(crate) fn header_value_str(headers: &reqwest::header::HeaderMap, key: &str) -> Option<String> {
    headers.get(key).and_then(|v| v.to_str().ok()).map(|s| s.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn make_headers(pairs: &[(&str, &str)]) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        for (key, value) in pairs {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(key.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        headers
    }

    #[test]
    fn detect_github_from_event_header() {
        let headers = make_headers(&[("x-github-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Github);
    }

    #[test]
    fn detect_github_from_delivery_header() {
        let headers = make_headers(&[("x-github-delivery", "abc-123")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Github);
    }

    #[test]
    fn detect_gitlab_from_event_header() {
        let headers = make_headers(&[("x-gitlab-event", "Push Hook")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitlab);
    }

    #[test]
    fn detect_gitlab_from_token_header() {
        let headers = make_headers(&[("x-gitlab-token", "secret")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitlab);
    }

    #[test]
    fn detect_gitea_from_event_header() {
        let headers = make_headers(&[("x-gitea-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitea);
    }

    #[test]
    fn detect_gitea_from_gogs_header() {
        let headers = make_headers(&[("x-gogs-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitea);
    }

    #[test]
    fn detect_bitbucket_from_event_key() {
        let headers = make_headers(&[("x-event-key", "repo:push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Bitbucket);
    }

    #[test]
    fn unknown_headers_return_error() {
        let headers = make_headers(&[("content-type", "application/json")]);
        assert!(GitProvider::from_headers(&headers).is_err());
    }

    #[test]
    fn empty_headers_return_error() {
        let headers = reqwest::header::HeaderMap::new();
        assert!(GitProvider::from_headers(&headers).is_err());
    }

    #[test]
    fn git_provider_display() {
        assert_eq!(GitProvider::Github.to_string(), "github");
        assert_eq!(GitProvider::Gitlab.to_string(), "gitlab");
        assert_eq!(GitProvider::Gitea.to_string(), "gitea");
        assert_eq!(GitProvider::Bitbucket.to_string(), "bitbucket");
    }

    #[test]
    fn header_value_str_extracts_present_key() {
        let headers = make_headers(&[("x-custom", "hello")]);
        assert_eq!(header_value_str(&headers, "x-custom"), Some("hello".to_string()));
    }

    #[test]
    fn header_value_str_returns_none_for_missing() {
        let headers = reqwest::header::HeaderMap::new();
        assert_eq!(header_value_str(&headers, "x-missing"), None);
    }

    #[test]
    fn webhook_event_serialization() {
        let event = WebhookEvent {
            provider: GitProvider::Github,
            kind: WebhookEventKind::Push,
            repository: "owner/repo".to_string(),
            r#ref: Some("main".to_string()),
            commit_sha: Some("abc123".to_string()),
            raw_body: serde_json::json!({}),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"github\""));
        assert!(json.contains("\"push\""));
    }
}
