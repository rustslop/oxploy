#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod deploy;
pub mod backup;
pub mod cleanup;
pub mod scheduler;

/// Job execution error type.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// Docker API error.
    #[error("docker error: {0}")]
    Docker(#[from] bollard::errors::Error),
    /// Database error.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
    /// IO error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// Generic error.
    #[error("{0}")]
    Other(String),
}

/// Result type for job operations.
pub type JobResult<T> = Result<T, JobError>;
