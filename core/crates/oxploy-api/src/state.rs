//! Application state shared across all handlers.

use oxploy_infra::docker::DockerClient;
use sea_orm::DatabaseConnection;
use std::sync::Arc;

use crate::ws::DeploymentEventBus;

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
    /// Pub/sub bus for real-time deployment events.
    pub event_bus: Arc<DeploymentEventBus>,
    /// Optional cron scheduler handle for live schedule management.
    pub scheduler: Option<Arc<oxploy_jobs::scheduler::JobScheduler>>,
}

impl AppState {
    /// Create a new application state.
    pub fn new(db: DatabaseConnection, config: AppConfig, docker: DockerClient) -> Self {
        Self {
            db,
            config: Arc::new(config),
            docker,
            event_bus: Arc::new(DeploymentEventBus::new()),
            scheduler: None,
        }
    }

    /// Create an application state for tests.
    #[allow(clippy::expect_used)]
    pub fn new_test(db: DatabaseConnection) -> Self {
        let config = AppConfig::default();
        let docker = DockerClient::connect_defaults()
            .expect("Test requires a running Docker daemon");
        Self::new(db, config, docker)
    }
}
