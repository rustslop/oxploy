#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod dockerfile;
pub mod compose;
pub mod nginx;
pub mod traefik_config;

/// Template error type.
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    /// IO error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// Template rendering error.
    #[error("template error: {0}")]
    Render(String),
}

/// Result type for template operations.
pub type TemplateResult<T> = Result<T, TemplateError>;
