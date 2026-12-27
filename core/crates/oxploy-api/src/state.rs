//! Application state shared across all handlers.

use oxploy_infra::docker::DockerClient;
use oxploy_infra::server::{ServerContext, is_local_server_id};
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
    /// Base URL of the remote template registry (`meta.json` +
    /// `blueprints/{id}/…` layout). Registry-backed compose endpoints read
    /// this instead of the compiled-in default, so an operator can point the
    /// catalog at any layout-compatible registry — the shipped default host
    /// is not deployed yet (TPL-012).
    pub templates_registry_url: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:3000".into(),
            secret: "change-me-in-production".into(),
            data_dir: "/var/lib/oxploy".into(),
            admin_dir: std::path::PathBuf::from("/usr/local/share/oxploy/admin"),
            admin_url: "http://localhost:3000".into(),
            templates_registry_url: oxploy_templates::registry::DEFAULT_REGISTRY_URL.to_owned(),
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
    /// Pub/sub bus for real-time deployment events.
    pub event_bus: Arc<DeploymentEventBus>,
    /// The named terminal sessions the panel holds (SRV-028).
    pub terminals: Arc<crate::terminal_sessions::TerminalSessions>,
    /// Live WebSocket connections by client IP (P18.S01): each upgrade
    /// takes a slot for the life of its socket, over the limit it is
    /// refused before the upgrade.
    pub ws_tracker: crate::middleware::ws_rate_limit::WsConnectionTracker,
    /// What the metrics agents of the servers pushed, by server (OBS-006).
    pub agent_metrics: Arc<oxploy_monitoring::agent::AgentMetrics>,
    /// The history of the containers of every server, on the disk of the
    /// panel (OBS-009). One store serves the API and the sampler of the
    /// local server.
    pub container_history: Arc<oxploy_monitoring::history::ContainerHistory>,
    /// What the panel measures of itself (OBS-013): one registry for the
    /// layer that counts requests and for `GET /metrics`.
    pub metrics: Arc<oxploy_monitoring::prometheus_endpoint::Metrics>,
    /// Optional cron scheduler handle for live schedule management.
    pub scheduler: Option<Arc<oxploy_jobs::scheduler::JobScheduler>>,
    /// AES-256-GCM encryption key for secrets at rest (parsed from `OXPLOY_DATA_KEY` hex).
    pub encryption_key: Option<Arc<Vec<u8>>>,
    /// Private local Docker override for test harnesses (e.g. stand-in daemon or
    /// daemon-less machines). Kept private so routers cannot bypass
    /// [`ServerContext`] (D-05, EXE-016).
    local_docker: Option<DockerClient>,
    /// Where DNS provider calls go instead of the Cloudflare API
    /// (`OXPLOY_DNS_API_BASE`), for a stand-in provider in tests.
    dns_api_base: Option<String>,
    /// Where SES API calls go instead of AWS SES (`OXPLOY_SES_API_BASE`), for a
    /// local fake SES endpoint in tests.
    ses_api_base: Option<String>,
    sns_api_base: Option<String>,
    /// Domain Connect settings resolved at startup from
    /// `OXPLOY_DOMAIN_CONNECT_*`, or set for a test: `None` when not
    /// configured, `Err` with the reason when set up wrong.
    domain_connect: Option<Result<crate::routers::managed_dns::DomainConnectSettings, String>>,
}

/// Resolve the encryption key from the raw `OXPLOY_DATA_KEY` value.
///
/// Neither way of ending up without a key is silent: an unset variable warns
/// that encryption at rest is off, and a set-but-malformed variable warns
/// that it was ignored (otherwise a typo would quietly degrade every
/// `enc:` write to plaintext). Handlers that must not store a secret
/// unencrypted check [`AppState::encryption_key`] and refuse the write.
fn resolve_encryption_key(raw: Option<&str>) -> Option<Arc<Vec<u8>>> {
    match raw {
        None => {
            tracing::warn!(
                "OXPLOY_DATA_KEY is not set — encryption at rest is disabled; handlers that \
                 require it (e.g. AI provider keys) will refuse to store secrets"
            );
            None
        }
        Some(hex) => match oxploy_auth::parse_key(hex) {
            // `parse_key` only checks hex; AES-256 needs exactly 32 bytes, and
            // a shorter key would otherwise surface as a panic at first use.
            Ok(key) if key.len() == 32 => Some(Arc::new(key)),
            Ok(key) => {
                tracing::warn!(
                    "OXPLOY_DATA_KEY must be a 32-byte hex key, got {} bytes — it is ignored \
                     and encryption at rest is disabled; handlers that require it (e.g. AI \
                     provider keys) will refuse to store secrets",
                    key.len()
                );
                None
            }
            Err(err) => {
                tracing::warn!(
                    "OXPLOY_DATA_KEY is set but invalid ({err}) — it is ignored and encryption \
                     at rest is disabled; handlers that require it (e.g. AI provider keys) \
                     will refuse to store secrets"
                );
                None
            }
        },
    }
}

/// The registry of the panel's own metrics (OBS-013).
#[allow(clippy::expect_used)] // a new registry and constant names cannot fail to register
fn panel_metrics() -> Arc<oxploy_monitoring::prometheus_endpoint::Metrics> {
    use oxploy_monitoring::prometheus_endpoint::Metrics;

    Arc::new(Metrics::new().expect("the families of the panel's metrics register"))
}

impl AppState {
    /// Create a new application state.
    pub fn new(db: DatabaseConnection, config: AppConfig) -> Self {
        let encryption_key =
            resolve_encryption_key(std::env::var("OXPLOY_DATA_KEY").ok().as_deref());

        let data_dir = std::path::PathBuf::from(&config.data_dir);
        Self {
            db,
            config: Arc::new(config),
            event_bus: Arc::new(DeploymentEventBus::new()),
            terminals: Arc::new(crate::terminal_sessions::TerminalSessions::default()),
            ws_tracker: crate::middleware::ws_rate_limit::WsConnectionTracker::new(),
            agent_metrics: Arc::new(oxploy_monitoring::agent::AgentMetrics::default()),
            container_history: Arc::new(oxploy_monitoring::history::ContainerHistory::new(
                oxploy_monitoring::history::dir_under(&data_dir),
            )),
            metrics: panel_metrics(),
            scheduler: None,
            encryption_key,
            local_docker: None,
            dns_api_base: std::env::var("OXPLOY_DNS_API_BASE")
                .ok()
                .map(|base| base.trim().trim_end_matches('/').to_owned())
                .filter(|base| !base.is_empty()),
            ses_api_base: std::env::var("OXPLOY_SES_API_BASE")
                .ok()
                .map(|base| base.trim().trim_end_matches('/').to_owned())
                .filter(|base| !base.is_empty()),
            sns_api_base: None,
            domain_connect: crate::routers::managed_dns::DomainConnectSettings::from_env(),
        }
    }

    /// Resolve a [`ServerContext`] for `server_id` (D-05).
    ///
    /// Local IDs (`None`, `""`, or `"local"`) use the local Docker client
    /// override when one was configured by the test harness and otherwise
    /// connect to the default local daemon. Any non-local `server_id` always
    /// resolves through [`ServerContext::resolve`] and never falls back to local.
    #[tracing::instrument(skip(self))]
    pub async fn resolve_server(
        &self,
        server_id: Option<&str>,
    ) -> Result<ServerContext, oxploy_infra::error::InfraError> {
        if is_local_server_id(server_id)
            && let Some(local) = &self.local_docker
        {
            return Ok(ServerContext::local(local.clone()));
        }
        ServerContext::resolve(&self.db, server_id).await
    }

    /// Create an application state for tests.
    ///
    /// Works without a Docker daemon (P01.S01): when the default connection
    /// fails, local [`ServerContext`] resolution uses a client that only errors
    /// when a request actually needs Docker, instead of panicking here.
    #[allow(clippy::expect_used)]
    pub fn new_test(db: DatabaseConnection) -> Self {
        let config = AppConfig::default();
        let docker = DockerClient::connect_defaults()
            .or_else(|_| DockerClient::connect_without_daemon())
            .expect("bollard's connect_with_http has no Err path");
        let mut state = Self::new(db, config);
        state.local_docker = Some(docker);
        // Tests get a generated encryption key.
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).expect("key gen");
        state.encryption_key = Some(Arc::new(key));
        state
    }

    /// Override the local [`DockerClient`] returned by [`Self::resolve_server`]
    /// for local server IDs in tests (for example an in-process stand-in daemon
    /// or [`DockerClient::connect_without_daemon`]). Never affects remote
    /// `server_id` resolution.
    pub fn set_local_docker(&mut self, docker: DockerClient) {
        self.local_docker = Some(docker);
    }

    /// Override where DNS provider calls go, for a stand-in Cloudflare in
    /// tests (`OXPLOY_DNS_API_BASE` sets the same for a whole process).
    pub fn set_dns_api_base(&mut self, base: impl Into<String>) {
        let base = base.into();
        self.dns_api_base = Some(base.trim().trim_end_matches('/').to_owned());
    }

    /// The base URL of the Cloudflare API, or of the stand-in set for tests.
    #[must_use]
    pub fn dns_api_base(&self) -> String {
        self.dns_api_base
            .clone()
            .unwrap_or_else(|| "https://api.cloudflare.com/client/v4".to_owned())
    }

    /// Override where SES calls go, for a local fake SES endpoint in tests.
    pub fn set_ses_api_base(&mut self, base: impl Into<String>) {
        let base = base.into();
        self.ses_api_base = Some(base.trim().trim_end_matches('/').to_owned());
    }

    /// The base URL of the SES API, or `None` to use the real AWS regional endpoint.
    #[must_use]
    pub fn ses_api_base(&self) -> Option<String> {
        self.ses_api_base.clone()
    }

    /// Fetch SNS certificates and subscription links from a fake, in tests. The
    /// addresses in a message are still checked as written.
    pub fn set_sns_api_base(&mut self, base: impl Into<String>) {
        self.sns_api_base = Some(base.into().trim_end_matches('/').to_owned());
    }

    /// Where SNS requests go instead of the address in the message.
    #[must_use]
    pub fn sns_api_base(&self) -> Option<&str> {
        self.sns_api_base.as_deref()
    }

    /// Set the Domain Connect settings, for a test with a throwaway key
    /// (`OXPLOY_DOMAIN_CONNECT_*` sets the same for a whole process, at
    /// startup). Uses the default service and key ids.
    pub fn set_domain_connect(
        &mut self,
        provider_id: impl Into<String>,
        private_key: impl Into<String>,
    ) {
        self.domain_connect = Some(Ok(crate::routers::managed_dns::DomainConnectSettings::new(
            provider_id.into(),
            private_key.into(),
        )));
    }

    /// The Domain Connect settings resolved at startup, or set for a test.
    #[must_use]
    pub(crate) fn domain_connect(
        &self,
    ) -> Option<Result<crate::routers::managed_dns::DomainConnectSettings, String>> {
        self.domain_connect.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_encryption_key;

    // The red-green pair for the final-audit bug: a malformed OXPLOY_DATA_KEY
    // used to be swallowed by `.ok()` and yield None with no signal; it must
    // still yield None (never panic, never a partial key) — the difference is
    // the warning emitted on that path, which is why the resolver exists as
    // a named function instead of an inline chain.
    #[test]
    fn resolve_encryption_key_malformed_yields_none() {
        assert!(resolve_encryption_key(Some("not-hex")).is_none());
        assert!(resolve_encryption_key(Some("abc123")).is_none()); // valid hex, wrong length
    }

    #[test]
    fn resolve_encryption_key_unset_yields_none() {
        assert!(resolve_encryption_key(None).is_none());
    }

    #[test]
    fn resolve_encryption_key_valid_yields_32_byte_key() {
        assert!(matches!(
            resolve_encryption_key(Some(&oxploy_auth::generate_key())),
            Some(key) if key.len() == 32
        ));
    }
}
