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

    /// An ACME certificate store error.
    #[error("ACME error: {0}")]
    Acme(#[from] crate::acme::AcmeError),
}

impl TraefikError {
    /// Convenience constructor for path errors.
    pub fn path_error(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Path { path: path.into(), message: message.into() }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn io_error_display() {
        let err =
            TraefikError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "file not found"));
        let msg = err.to_string();
        assert!(msg.contains("I/O error"));
        assert!(msg.contains("file not found"));
    }

    #[test]
    fn config_error_display() {
        let err = TraefikError::Config("invalid middleware".to_string());
        let msg = err.to_string();
        assert!(msg.contains("Configuration error"));
        assert!(msg.contains("invalid middleware"));
    }

    #[test]
    fn path_error_display() {
        let err = TraefikError::Path {
            path: PathBuf::from("/etc/traefik/dynamic.yml"),
            message: "not a file".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("/etc/traefik/dynamic.yml"));
        assert!(msg.contains("not a file"));
    }

    #[test]
    fn path_error_convenience_constructor() {
        let err = TraefikError::path_error("/tmp/test", "some issue");
        let msg = err.to_string();
        assert!(msg.contains("/tmp/test"));
        assert!(msg.contains("some issue"));
    }

    #[test]
    fn yaml_error_from_serde_yaml() {
        let result = serde_yaml::from_str::<serde_yaml::Value>(": invalid: yaml: [");
        assert!(result.is_err());
        let err = TraefikError::Yaml(result.unwrap_err());
        let msg = err.to_string();
        assert!(msg.contains("YAML error"));
    }
}
