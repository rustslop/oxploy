//! Unified error types for the infrastructure layer.

#![allow(clippy::large_enum_variant)]

use std::path::PathBuf;

/// Lightweight string error that implements `Error + Send + Sync`.
/// Used to carry ad-hoc SSH/SFTP error messages without losing the error trait.
#[derive(Debug)]
struct StringError(String);

impl std::fmt::Display for StringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StringError {}

/// Errors produced by infrastructure operations.
#[derive(Debug, thiserror::Error)]
pub enum InfraError {
    /// Docker-related error.
    #[error("Docker error: {0}")]
    Docker(#[from] bollard::errors::Error),

    /// SSH-related error.
    #[error("SSH error: {0}")]
    Ssh(Box<dyn std::error::Error + Send + Sync>),

    /// SFTP-related error.
    #[error("SFTP error: {0}")]
    Sftp(Box<dyn std::error::Error + Send + Sync>),

    /// Git-related error.
    #[error("Git error: {0}")]
    Git(#[from] git2::Error),

    /// S3-related error.
    #[error("S3 error: {0}")]
    S3(#[from] crate::s3::S3Error),

    /// IO-related error.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// Path-related error.
    #[error("Invalid path: {0}")]
    InvalidPath(PathBuf),

    /// Generic operation failure.
    #[error("Operation failed: {0}")]
    OperationFailed(String),

    /// License validation / activation error.
    #[error("License error: {0}")]
    License(#[from] crate::db::services::license::LicenseError),
}

impl InfraError {
    /// Create an SSH error from an ad-hoc string message.
    pub(crate) fn ssh_msg(msg: impl Into<String>) -> Self {
        Self::Ssh(Box::new(StringError(msg.into())))
    }

    /// Create an SFTP error from an ad-hoc string message.
    #[allow(dead_code)]
    pub(crate) fn sftp_msg(msg: impl Into<String>) -> Self {
        Self::Sftp(Box::new(StringError(msg.into())))
    }
}

impl From<russh_sftp::client::error::Error> for InfraError {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        Self::Sftp(Box::new(e))
    }
}

impl From<russh::Error> for InfraError {
    fn from(e: russh::Error) -> Self {
        Self::Ssh(Box::new(e))
    }
}
