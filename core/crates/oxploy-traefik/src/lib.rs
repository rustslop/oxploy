//! Traefik configuration I/O operations for Oxploy.
//!
//! This crate provides atomic file-level operations for reading, writing, and
//! managing Traefik dynamic configuration files, as well as helpers for
//! generating Docker / Compose labels and performing initial Traefik setup.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod acme;
pub mod error;
pub mod labels;
pub mod middleware;
pub mod reader;
pub mod routes;
pub mod rules;
pub mod setup;
pub mod version;
pub mod writer;

// Re-export core domain types for convenience
pub use oxploy_domain::traefik::{
    TraefikDynamicConfig, TraefikHealthCheck, TraefikHttpConfig, TraefikLoadBalancer,
    TraefikMiddleware, TraefikRouter, TraefikServer, TraefikService, TraefikTlsConfig,
};
pub use oxploy_domain::types::CertificateType;

// Re-export error type
pub use error::TraefikError;

// Re-export high-level writer types
pub use writer::{ConfigWriter, DEFAULT_TRAEFIK_DIR, DYNAMIC_DIR_NAME};

use std::collections::HashMap;
use std::path::Path;

use oxploy_proxy::{
    ProxyAppConfig, ProxyAppRoutes, ProxyContainerSpec, ProxyError, ProxyLabelInput, ProxyType,
    ReverseProxy,
};

/// Traefik reverse proxy implementation.
///
/// Wraps the existing `setup`, `ConfigWriter`, and `labels` modules behind
/// the [`ReverseProxy`] trait.
#[derive(Debug, Clone)]
pub struct TraefikProxy {
    /// Traefik container image (e.g., "traefik:v3").
    pub image: String,
}

impl TraefikProxy {
    /// Build the Traefik container spec with additional process env entries.
    ///
    /// DNS-01 challenge providers (lego) read their credentials from the
    /// Traefik PROCESS ENV, never from the static config file — the API uses
    /// this to recreate the proxy container with provider credentials
    /// injected as env so the secrets stay out of `traefik.yml` at rest.
    pub fn container_spec_with_env(
        &self,
        base_path: &Path,
        network_name: &str,
        extra_env: HashMap<String, String>,
    ) -> ProxyContainerSpec {
        let traefik_dir_str = base_path.to_string_lossy().to_string();

        ProxyContainerSpec {
            name: self.container_name().to_owned(),
            image: self.image.clone(),
            env: extra_env,
            labels: HashMap::from([
                ("com.oxploy.managed".to_owned(), "true".to_owned()),
                ("com.oxploy.proxy".to_owned(), "traefik".to_owned()),
            ]),
            binds: vec![
                format!("{traefik_dir_str}:/etc/oxploy/traefik:rw"),
                "/var/run/docker.sock:/var/run/docker.sock:ro".to_owned(),
            ],
            port_bindings: vec![
                (80, 80, "tcp".to_owned()),
                (443, 443, "tcp".to_owned()),
                (443, 443, "udp".to_owned()),
                (8080, 8080, "tcp".to_owned()),
            ],
            network: Some(network_name.to_owned()),
            restart_policy: Some("always".to_owned()),
            cmd: vec![
                "--configFile".to_owned(),
                format!("{TRAEFIK_CONTAINER_CONFIG_DIR}/traefik.yml"),
            ],
        }
    }
    /// Build the container spec with host-side entry ports (DIV-22) in front
    /// of the entrypoints `entry` names (PRX-028).
    ///
    /// `oxploy setup` binds the container on the ports of its entrypoints,
    /// which it moves to `TRAEFIK_PORT`, `TRAEFIK_SSL_PORT` and
    /// `TRAEFIK_HTTP3_PORT`. The first host port is bound in front of `web`,
    /// the second in front of `websecure` and of its HTTP/3 port, so a
    /// container made again is reached where Traefik listens inside it.
    #[allow(clippy::similar_names)] // http/https entry ports — the names ARE the semantics
    pub fn container_spec_with_ports(
        &self,
        base_path: &Path,
        network_name: &str,
        extra_env: HashMap<String, String>,
        http_port: u16,
        https_port: u16,
        entry: setup::EntryPointPorts,
    ) -> ProxyContainerSpec {
        let mut spec = self.container_spec_with_env(base_path, network_name, extra_env);
        spec.port_bindings = vec![
            (http_port, entry.web, "tcp".to_owned()),
            (https_port, entry.websecure, "tcp".to_owned()),
            (https_port, entry.http3, "udp".to_owned()),
            (8080, 8080, "tcp".to_owned()),
        ];
        spec
    }
}

impl Default for TraefikProxy {
    fn default() -> Self {
        Self { image: "traefik:v3".to_owned() }
    }
}

/// Name of the managed Traefik container (single source for inspect /
/// restart / recreate flows).
pub const TRAEFIK_CONTAINER_NAME: &str = "oxploy-traefik";

/// In-container mount target of the Traefik config directory.
///
/// The host-side `{data_dir}/traefik` directory is bind-mounted here by
/// [`TraefikProxy::container_spec_with_env`], and the container reads its
/// static config via `--configFile {TRAEFIK_CONTAINER_CONFIG_DIR}/traefik.yml`.
/// Paths written INTO traefik.yml (file-provider directory, acme storage)
/// must use these CONTAINER-side paths — they resolve inside the container,
/// where the host data_dir path does not exist.
pub const TRAEFIK_CONTAINER_CONFIG_DIR: &str = "/etc/oxploy/traefik";

impl ReverseProxy for TraefikProxy {
    fn proxy_type(&self) -> ProxyType {
        ProxyType::Traefik
    }

    fn container_name(&self) -> &str {
        TRAEFIK_CONTAINER_NAME
    }

    fn generate_labels(&self, input: &ProxyLabelInput) -> HashMap<String, String> {
        labels::generate_compose_labels(&input.app_name, &input.domain, input.port, input.https)
    }

    fn write_initial_config(&self, base_path: &Path) -> Result<(), ProxyError> {
        setup::setup_traefik_sync(base_path)
            .map_err(|e| ProxyError::InvalidConfig(e.to_string()))?;
        Ok(())
    }

    fn initial_config(&self) -> oxploy_proxy::ProxyInitialConfig {
        setup::initial_config()
    }

    fn container_spec(&self, base_path: &Path, network_name: &str) -> ProxyContainerSpec {
        self.container_spec_with_env(base_path, network_name, HashMap::new())
    }

    fn write_app_config(
        &self,
        base_path: &Path,
        app_name: &str,
        config: &ProxyAppConfig,
    ) -> Result<(), ProxyError> {
        let domain = config.domains.first().map_or("_", String::as_str);
        let entrypoint = if config.https { "websecure" } else { "web" };
        let router_name = format!("oxploy-{app_name}-{entrypoint}");
        let service_name = format!("oxploy-{app_name}-service");

        let mut routers = HashMap::new();
        let mut router = TraefikRouter::new(format!("Host(`{domain}`)"), service_name.clone());
        router.entrypoints = vec![entrypoint.to_owned()];
        if config.https {
            router.tls = Some(TraefikTlsConfig::letsencrypt());
        }
        routers.insert(router_name, router);

        let mut services = HashMap::new();
        services.insert(
            service_name,
            TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(format!(
                "http://{app_name}:{}",
                config.port
            ))])),
        );

        let dynamic_config =
            TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, HashMap::new()));

        let writer = ConfigWriter::new(base_path);
        writer
            .write_app_config(app_name, &dynamic_config)
            .map_err(|e| ProxyError::InvalidConfig(e.to_string()))?;
        Ok(())
    }

    fn remove_app_config(&self, base_path: &Path, app_name: &str) -> Result<(), ProxyError> {
        let writer = ConfigWriter::new(base_path);
        writer.remove_app_config(app_name).map_err(|e| ProxyError::InvalidConfig(e.to_string()))?;
        Ok(())
    }

    fn capabilities(&self) -> &'static oxploy_proxy::ProxyCapabilities {
        &oxploy_proxy::ProxyCapabilities::TRAEFIK
    }

    fn render_app_routes(
        &self,
        routes: &ProxyAppRoutes,
    ) -> Result<Vec<oxploy_proxy::ProxyConfigFile>, ProxyError> {
        routes::render_app_routes(routes)
    }

    fn app_route_files(&self, app_name: &str) -> Vec<std::path::PathBuf> {
        vec![routes::app_route_file(app_name)]
    }

    fn probe_command(&self) -> Option<String> {
        Some(routes::PROBE_COMMAND.to_owned())
    }
}
