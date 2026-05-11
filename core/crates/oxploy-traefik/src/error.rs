//! Error types for Traefik I/O operations.

use std::path::PathBuf;

use oxploy_domain::DomainError;
use thiserror::Error;

/// Errors that can occur during Traefik configuration I/O.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TraefikError {
    /// A filesystem I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A YAML serialization or deserialization error occurred.
    #[error("YAML error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    /// A configuration validation or semantic error occurred.
    #[error("Configuration error: {0}")]
    Config(String),

    /// A path-related error (e.g., expected file, found directory).
    #[error("Path error at {path}: {message}")]
    Path {
        /// The problematic path.
        path: PathBuf,
        /// Human-readable description of the issue.
        message: String,
    },

    /// A domain-layer error propagated from [`oxploy_domain`].
    #[error("Domain error: {0}")]
    Domain(#[from] DomainError),
}

impl TraefikError {
    /// Convenience constructor for path errors.
    pub fn path_error(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Path { path: path.into(), message: message.into() }
    }
}
