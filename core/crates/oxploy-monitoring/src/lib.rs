#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod metrics;
pub mod health;
pub mod container_watcher;

/// Monitoring error type.
#[derive(Debug, thiserror::Error)]
pub enum MonitorError {
    /// Docker error.
    #[error("docker error: {0}")]
    Docker(#[from] bollard::errors::Error),
    /// Database error.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
}

/// Result type for monitoring operations.
pub type MonitorResult<T> = Result<T, MonitorError>;
