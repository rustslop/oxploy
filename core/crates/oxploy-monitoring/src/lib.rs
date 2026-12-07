#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod access_log;
pub mod agent;
pub mod alert;
pub mod container_watcher;
pub mod health;
pub mod history;
pub mod metrics;
pub mod prometheus_endpoint;
pub mod storage;
pub mod traffic;

/// Monitoring error type.
#[derive(Debug, thiserror::Error)]
pub enum MonitorError {
    /// Docker error.
    #[error("docker error: {0}")]
    Docker(#[from] bollard::errors::Error),
    /// Database error.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
    /// I/O error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization / deserialization error.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    /// A GeoIP database cannot be read.
    #[error("geoip error: {0}")]
    GeoIp(String),
}

/// Result type for monitoring operations.
pub type MonitorResult<T> = Result<T, MonitorError>;
