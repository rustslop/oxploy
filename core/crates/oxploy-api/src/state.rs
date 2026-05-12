//! Application state shared across all handlers.

use oxploy_infra::docker::DockerClient;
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
    /// Admin SPA static files directory.
    pub admin_dir: std::path::PathBuf,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:3000".into(),
            secret: "change-me-in-production".into(),
            data_dir: "/var/lib/oxploy".into(),
            admin_dir: std::path::PathBuf::from("/usr/local/share/oxploy/admin"),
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
    /// Docker client connected to the local daemon.
    pub docker: DockerClient,
}

impl AppState {
    /// Create a new application state.
    pub fn new(db: DatabaseConnection, config: AppConfig, docker: DockerClient) -> Self {
        Self {
            db,
            config: Arc::new(config),
            docker,
        }
    }

    /// Create an application state for tests.
    ///
    /// Connects to the Docker daemon using platform defaults. Panics if Docker
    /// is not available (tests that require Docker should run inside a CI
    /// environment with Docker-in-Docker or testcontainers).
    /// Create an application state for tests.
    ///
    /// Connects to the Docker daemon using platform defaults. Panics if Docker
    /// is not available (tests that require Docker should run inside a CI
    /// environment with Docker-in-Docker or testcontainers).
    #[allow(clippy::expect_used)]
    pub fn new_test(db: DatabaseConnection) -> Self {
        let config = AppConfig::default();
        let docker = DockerClient::connect_defaults()
            .expect("Test requires a running Docker daemon");
        Self::new(db, config, docker)
    }
}
