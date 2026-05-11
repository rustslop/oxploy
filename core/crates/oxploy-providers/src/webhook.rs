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
