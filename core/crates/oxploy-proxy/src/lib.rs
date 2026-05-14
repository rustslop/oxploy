//! Reverse proxy abstraction for Oxploy.
//!
//! Defines a trait that allows swapping between Traefik and Caddy as the
//! platform's reverse proxy. Each implementation manages its own container
//! lifecycle, config file generation, and routing configuration.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod error;

use std::collections::HashMap;
use std::path::Path;

pub use error::ProxyError;

/// Which reverse proxy backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyType {
    /// Traefik reverse proxy (default).
    Traefik,
    /// Caddy reverse proxy.
    Caddy,
}

impl ProxyType {
    /// Parse from a string (case-insensitive).
    ///
    /// # Errors
    ///
    /// Returns an error if the string is not "traefik" or "caddy".
    pub fn from_str_ci(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "traefik" => Ok(Self::Traefik),
            "caddy" => Ok(Self::Caddy),
            other => Err(format!(
                "Unknown proxy type: {other}. Must be 'traefik' or 'caddy'"
            )),
        }
    }
}

impl std::fmt::Display for ProxyType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Traefik => write!(f, "traefik"),
            Self::Caddy => write!(f, "caddy"),
        }
    }
}

/// Specification for a reverse proxy container.
///
/// This is a pure data struct — the caller uses `DockerClient` to act on it.
/// No Docker dependency in this crate.
#[derive(Debug, Clone)]
pub struct ProxyContainerSpec {
    /// Container name (e.g., "oxploy-traefik").
    pub name: String,
    /// Container image (e.g., "traefik:v3").
    pub image: String,
    /// Environment variables.
    pub env: HashMap<String, String>,
    /// Docker labels.
    pub labels: HashMap<String, String>,
    /// Bind mounts (host:container[:flags]).
    pub binds: Vec<String>,
    /// Port bindings as (host_port, container_port, protocol).
    pub port_bindings: Vec<(u16, u16, String)>,
    /// Network to attach to.
    pub network: Option<String>,
    /// Restart policy (e.g., "always").
    pub restart_policy: Option<String>,
    /// Command arguments.
    pub cmd: Vec<String>,
}

/// Input for generating Docker routing labels.
#[derive(Debug, Clone)]
pub struct ProxyLabelInput {
    /// Application / service identifier.
    pub app_name: String,
    /// External hostname.
    pub domain: String,
    /// Internal container port.
    pub port: u16,
    /// Whether to enable HTTPS.
    pub https: bool,
}

/// Application routing configuration (proxy-agnostic).
///
/// Each proxy implementation translates this into its native format
/// (YAML dynamic config for Traefik, Caddyfile snippet for Caddy).
#[derive(Debug, Clone)]
pub struct ProxyAppConfig {
    /// External domains for this app.
    pub domains: Vec<String>,
    /// Internal container port.
    pub port: u16,
    /// Whether to enable HTTPS.
    pub https: bool,
}

/// Trait that all reverse proxy implementations must satisfy.
///
/// No Docker dependency — `container_spec()` returns a data struct that
/// the caller passes to `DockerClient`. This avoids circular crate deps.
pub trait ReverseProxy: Send + Sync {
    /// Return the proxy type identifier.
    fn proxy_type(&self) -> ProxyType;

    /// The canonical container name for this proxy.
    fn container_name(&self) -> &str;

    /// Generate Docker labels for routing to a service.
    fn generate_labels(&self, input: &ProxyLabelInput) -> HashMap<String, String>;

    /// Write the initial static configuration files.
    ///
    /// Called during `oxploy setup` and on first boot.
    fn write_initial_config(&self, base_path: &Path) -> Result<(), ProxyError>;

    /// Build the container specification for this proxy.
    ///
    /// The caller uses `DockerClient` to create and start the container.
    fn container_spec(&self, base_path: &Path, network_name: &str) -> ProxyContainerSpec;

    /// Write a routing config for a specific application.
    fn write_app_config(
        &self,
        base_path: &Path,
        app_name: &str,
        config: &ProxyAppConfig,
    ) -> Result<(), ProxyError>;

    /// Remove the routing config for a specific application.
    fn remove_app_config(&self, base_path: &Path, app_name: &str) -> Result<(), ProxyError>;
}
