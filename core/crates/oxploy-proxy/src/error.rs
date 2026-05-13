//! Reverse proxy error types.

use std::path::PathBuf;

/// Errors produced by reverse proxy operations.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A YAML serialization/deserialization error.
    #[error("YAML error: {0}")]
    Yaml(String),
    /// A config file was not found.
    #[error("Config not found: {0}")]
    ConfigNotFound(PathBuf),
    /// An invalid domain or path was provided.
    #[error("Invalid proxy config: {0}")]
    InvalidConfig(String),
}
