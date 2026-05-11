//! Unified error types for the infrastructure layer.

#![allow(clippy::large_enum_variant)]

use std::path::PathBuf;

/// Errors produced by infrastructure operations.
#[derive(Debug, thiserror::Error)]
pub enum InfraError {
    /// Docker-related error.
    #[error("Docker error: {0}")]
    Docker(#[from] bollard::errors::Error),

    /// SSH-related error.
    #[error("SSH error: {0}")]
    Ssh(String),

    /// SFTP-related error.
    #[error("SFTP error: {0}")]
    Sftp(String),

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
}

impl From<russh_sftp::client::error::Error> for InfraError {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        Self::Sftp(e.to_string())
    }
}

impl From<russh::Error> for InfraError {
    fn from(e: russh::Error) -> Self {
        Self::Ssh(e.to_string())
    }
}
