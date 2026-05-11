//! Application state shared across all handlers.

use sea_orm::DatabaseConnection;
use std::sync::Arc;

/// Application configuration.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Server bind address.
    pub bind_addr: String,
    /// JWT or session secret.
    pub secret: String,
    /// Data directory.
    pub data_dir: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:3000".into(),
            secret: "change-me-in-production".into(),
            data_dir: "/var/lib/oxploy".into(),
        }
    }
}

/// Shared application state.
#[derive(Debug, Clone)]
pub struct AppState {
    /// Database connection pool.
    pub db: DatabaseConnection,
    /// Application configuration.
    pub config: Arc<AppConfig>,
}

impl AppState {
    /// Create a new application state.
    pub fn new(db: DatabaseConnection, config: AppConfig) -> Self {
        Self { db, config: Arc::new(config) }
    }
}
