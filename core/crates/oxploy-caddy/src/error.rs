//! Caddy reverse proxy error types.

/// Errors produced by Caddy proxy operations.
#[derive(Debug, thiserror::Error)]
pub enum CaddyError {
    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// An invalid configuration.
    #[error("Invalid config: {0}")]
    InvalidConfig(String),
}
