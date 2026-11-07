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
    /// Public URL of the admin UI (used for password-reset links, CORS, etc.).
    pub admin_url: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:3000".into(),
            secret: "change-me-in-production".into(),
            data_dir: "/var/lib/oxploy".into(),
            admin_dir: std::path::PathBuf::from("/usr/local/share/oxploy/admin"),
            admin_url: "http://localhost:3000".into(),
        }
    }
}

impl AppConfig {
    /// Return the public admin URL (for password-reset links, CORS origins, etc.).
    #[must_use]
    pub fn admin_url(&self) -> &str {
        &self.admin_url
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
    /// AES-256-GCM encryption key for secrets at rest (parsed from `OXPLOY_DATA_KEY` hex).
    pub encryption_key: Option<Arc<Vec<u8>>>,
}

impl AppState {
    /// Create a new application state.
    pub fn new(db: DatabaseConnection, config: AppConfig, docker: DockerClient) -> Self {
        let encryption_key = std::env::var("OXPLOY_DATA_KEY")
            .ok()
            .and_then(|hex| oxploy_auth::parse_key(&hex).ok())
            .map(Arc::new);

        Self {
            db,
            config: Arc::new(config),
            docker,
            event_bus: Arc::new(DeploymentEventBus::new()),
            scheduler: None,
            encryption_key,
        }
    }

    /// Create an application state for tests.
    ///
    /// Works without a Docker daemon (P01.S01): when the default connection
    /// fails, the state gets a client that only errors when a request
    /// actually needs Docker, instead of panicking here.
    #[allow(clippy::expect_used)]
    pub fn new_test(db: DatabaseConnection) -> Self {
        let config = AppConfig::default();
        let docker = DockerClient::connect_defaults()
            .or_else(|_| DockerClient::connect_without_daemon())
            .expect("bollard's connect_with_http has no Err path");
        let mut state = Self::new(db, config, docker);
        // Tests get a generated encryption key.
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).expect("key gen");
        state.encryption_key = Some(Arc::new(key));
        state
    }
}
