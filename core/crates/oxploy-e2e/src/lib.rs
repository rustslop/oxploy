//! End-to-end harness for Oxploy (P01.S02).
//!
//! The runner starts a throwaway environment on a Docker daemon: `docker:dind`,
//! Postgres, an S3 server and a local webhook sink. It boots the real `oxploy`
//! binary against them, creates an admin, and hands every scenario its own
//! clean environment with a typed API client. The environment is removed again
//! afterwards, whether the scenario passed, failed or was interrupted.
//!
//! Nothing here needs anything from the machine but Docker: the Git repository
//! a build clones is written and served by the runner itself, and the webhook
//! sink is a task in the runner process.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod api;
pub mod checks;
pub mod cloudflare;
pub mod docker;
pub mod env;
pub mod fake_github;
pub mod fake_hetzner;
pub mod fake_ngrok;
pub mod fake_ses;
pub mod git;
pub mod nodes;
pub mod oidc;
pub mod releases;
pub mod report;
pub mod runner;
pub mod scenarios;
pub mod signal;
pub mod sink;
pub mod stack;
pub mod telegram;

/// Something the harness itself could not do.
#[derive(Debug, thiserror::Error)]
pub enum E2eError {
    /// Talking to a Docker daemon.
    #[error("docker: {0}")]
    Docker(#[from] bollard::errors::Error),
    /// Talking to the server under test, or to a throwaway container.
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    /// The file system or a child process.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A body that was not the JSON the client expected.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// Writing the sample repository.
    #[error("git: {0}")]
    Git(#[from] git2::Error),
    /// An API path that is not a URL under the server's base.
    #[error("url: {0}")]
    Url(#[from] url::ParseError),
    /// Everything else, in words.
    #[error("{0}")]
    Other(String),
}

impl From<String> for E2eError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

/// Why a scenario stopped before it had run every check.
#[derive(Debug, Clone)]
pub struct Failure {
    /// What happened, in words. Never a password, a token or an env value.
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Failure {
    /// A failure with its message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }

    /// A prerequisite the scenario cannot go on without.
    #[must_use]
    pub fn need(label: &str) -> Self {
        Self::new(format!("{label} is empty"))
    }
}

impl From<E2eError> for Failure {
    fn from(error: E2eError) -> Self {
        Self::new(error.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        E2eError::from(error).into()
    }
}
