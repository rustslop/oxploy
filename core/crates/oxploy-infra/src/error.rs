//! Error types for the infrastructure layer.

use std::path::PathBuf;

/// Errors that can occur within the infrastructure layer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InfraError {
    // -- Database errors --
    /// A database operation failed.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),

    /// A migration failed.
    #[error("migration error: {0}")]
    Migration(String),

    // -- Docker errors --
    /// A Docker API operation failed.
    #[error("docker error: {0}")]
    Docker(#[from] bollard::errors::Error),

    /// Container not found.
    #[error("container not found: {id}")]
    ContainerNotFound {
        /// Container ID or name.
        id: String,
    },

    /// Container operation failed.
    #[error("container operation failed for '{id}': {reason}")]
    ContainerOperation {
        /// Container ID or name.
        id: String,
        /// Failure reason.
        reason: String,
    },

    // -- Git errors --
    /// A Git operation failed.
    #[error("git error: {0}")]
    Git(#[from] git2::Error),

    /// Git clone failed.
    #[error("git clone failed for '{url}': {reason}")]
    GitClone {
        /// Repository URL.
        url: String,
        /// Failure reason.
        reason: String,
    },

    /// Git pull failed.
    #[error("git pull failed for '{path}': {reason}")]
    GitPull {
        /// Local repository path.
        path: PathBuf,
        /// Failure reason.
        reason: String,
    },

    // -- SSH errors --
    /// An SSH operation failed.
    #[error("ssh error: {0}")]
    Ssh(String),

    /// SSH connection failed.
    #[error("ssh connection failed to {host}:{port}: {reason}")]
    SshConnect {
        /// Remote host.
        host: String,
        /// Remote port.
        port: u16,
        /// Failure reason.
        reason: String,
    },

    /// SSH command execution failed.
    #[error("ssh command failed on {host}: {reason}")]
    SshCommand {
        /// Remote host.
        host: String,
        /// Failure reason.
        reason: String,
    },

    /// SSH file upload failed.
    #[error("ssh file upload failed: {reason}")]
    SshUpload {
        /// Failure reason.
        reason: String,
    },

    // -- S3 / object storage errors --
    /// An S3 / object storage operation failed.
    #[error("s3 error: {0}")]
    S3(String),

    // -- I/O errors --
    /// A filesystem I/O error occurred.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// A configuration error occurred.
    #[error("configuration error: {0}")]
    Config(String),

    /// Request timeout.
    #[error("request timed out: {0}")]
    Timeout(String),

    /// Serialization / deserialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

impl From<russh_sftp::client::error::Error> for InfraError {
    fn from(err: russh_sftp::client::error::Error) -> Self {
        InfraError::Ssh(err.to_string())
    }
}
