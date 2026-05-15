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
            other => Err(format!("Unknown proxy type: {other}. Must be 'traefik' or 'caddy'")),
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ── ProxyType construction ────────────────────────────────────────────

    #[test]
    fn proxy_type_equality() {
        assert_eq!(ProxyType::Traefik, ProxyType::Traefik);
        assert_eq!(ProxyType::Caddy, ProxyType::Caddy);
        assert_ne!(ProxyType::Traefik, ProxyType::Caddy);
    }

    #[test]
    fn proxy_type_copy() {
        let a = ProxyType::Caddy;
        let b = a;
        assert_eq!(a, b);
    }

    #[test]
    fn proxy_type_clone() {
        let a = ProxyType::Traefik;
        let b = a;
        assert_eq!(a, b);
    }

    // ── ProxyType::from_str_ci ────────────────────────────────────────────

    #[test]
    fn from_str_ci_traefik() {
        assert_eq!(ProxyType::from_str_ci("traefik").unwrap(), ProxyType::Traefik);
    }

    #[test]
    fn from_str_ci_caddy() {
        assert_eq!(ProxyType::from_str_ci("caddy").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_uppercase() {
        assert_eq!(ProxyType::from_str_ci("TRAEFIK").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("CADDY").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_mixed_case() {
        assert_eq!(ProxyType::from_str_ci("TrAeFiK").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("CaDdY").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_trims_whitespace() {
        assert_eq!(ProxyType::from_str_ci("  traefik  ").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("\tcaddy\n").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_empty_string() {
        let err = ProxyType::from_str_ci("").unwrap_err();
        assert!(err.contains("Unknown proxy type"), "got: {err}");
    }

    #[test]
    fn from_str_ci_whitespace_only() {
        let err = ProxyType::from_str_ci("   ").unwrap_err();
        assert!(err.contains("Unknown proxy type"), "got: {err}");
    }

    #[test]
    fn from_str_ci_unknown_value() {
        let err = ProxyType::from_str_ci("nginx").unwrap_err();
        assert!(err.contains("nginx"), "got: {err}");
        assert!(err.contains("traefik"), "got: {err}");
        assert!(err.contains("caddy"), "got: {err}");
    }

    // ── ProxyType Display ─────────────────────────────────────────────────

    #[test]
    fn display_traefik() {
        assert_eq!(format!("{}", ProxyType::Traefik), "traefik");
    }

    #[test]
    fn display_caddy() {
        assert_eq!(format!("{}", ProxyType::Caddy), "caddy");
    }

    // ── ProxyType serde serialize ─────────────────────────────────────────

    #[test]
    fn serialize_traefik() {
        let json = serde_json::to_string(&ProxyType::Traefik).unwrap();
        assert_eq!(json, "\"traefik\"");
    }

    #[test]
    fn serialize_caddy() {
        let json = serde_json::to_string(&ProxyType::Caddy).unwrap();
        assert_eq!(json, "\"caddy\"");
    }

    // ── ProxyType serde deserialize ───────────────────────────────────────

    #[test]
    fn deserialize_traefik() {
        let pt: ProxyType = serde_json::from_str("\"traefik\"").unwrap();
        assert_eq!(pt, ProxyType::Traefik);
    }

    #[test]
    fn deserialize_caddy() {
        let pt: ProxyType = serde_json::from_str("\"caddy\"").unwrap();
        assert_eq!(pt, ProxyType::Caddy);
    }

    #[test]
    fn deserialize_uppercase_fails() {
        let res = serde_json::from_str::<ProxyType>("\"TRAEFIK\"");
        assert!(res.is_err(), "expected uppercase to fail in serde");
    }

    #[test]
    fn deserialize_unknown_fails() {
        let res = serde_json::from_str::<ProxyType>("\"nginx\"");
        assert!(res.is_err());
    }

    #[test]
    fn deserialize_empty_string_fails() {
        let res = serde_json::from_str::<ProxyType>("\"\"");
        assert!(res.is_err());
    }

    #[test]
    fn roundtrip_serde() {
        for pt in [ProxyType::Traefik, ProxyType::Caddy] {
            let json = serde_json::to_string(&pt).unwrap();
            let back: ProxyType = serde_json::from_str(&json).unwrap();
            assert_eq!(pt, back);
        }
    }

    // ── ProxyType Debug ───────────────────────────────────────────────────

    #[test]
    fn debug_proxy_type() {
        assert!(format!("{:?}", ProxyType::Traefik).contains("Traefik"));
        assert!(format!("{:?}", ProxyType::Caddy).contains("Caddy"));
    }

    // ── ProxyContainerSpec ────────────────────────────────────────────────

    #[test]
    fn container_spec_construction() {
        let mut env = HashMap::new();
        env.insert("KEY".into(), "value".into());
        let mut labels = HashMap::new();
        labels.insert("traefik.enable".into(), "true".into());
        let spec = ProxyContainerSpec {
            name: "oxploy-traefik".into(),
            image: "traefik:v3".into(),
            env: env.clone(),
            labels: labels.clone(),
            binds: vec!["/var/run/docker.sock:/var/run/docker.sock:ro".into()],
            port_bindings: vec![(80, 80, "tcp".into()), (443, 443, "tcp".into())],
            network: Some("dokploy-network".into()),
            restart_policy: Some("always".into()),
            cmd: vec![],
        };
        assert_eq!(spec.name, "oxploy-traefik");
        assert_eq!(spec.image, "traefik:v3");
        assert_eq!(spec.env.get("KEY").unwrap(), "value");
        assert_eq!(spec.labels.get("traefik.enable").unwrap(), "true");
        assert_eq!(spec.binds.len(), 1);
        assert_eq!(spec.port_bindings.len(), 2);
        assert_eq!(spec.port_bindings[0], (80, 80, "tcp".into()));
        assert_eq!(spec.network.as_deref(), Some("dokploy-network"));
        assert_eq!(spec.restart_policy.as_deref(), Some("always"));
        assert!(spec.cmd.is_empty());
    }

    #[test]
    fn container_spec_clone() {
        let spec = ProxyContainerSpec {
            name: "test".into(),
            image: "img:latest".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        let cloned = spec.clone();
        assert_eq!(cloned.name, spec.name);
    }

    #[test]
    fn container_spec_debug() {
        let spec = ProxyContainerSpec {
            name: "my-proxy".into(),
            image: "img:1".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        let dbg = format!("{spec:?}");
        assert!(dbg.contains("my-proxy"));
    }

    #[test]
    fn container_spec_empty_fields() {
        let spec = ProxyContainerSpec {
            name: String::new(),
            image: String::new(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        assert!(spec.name.is_empty());
        assert!(spec.image.is_empty());
        assert!(spec.env.is_empty());
        assert!(spec.labels.is_empty());
        assert!(spec.binds.is_empty());
        assert!(spec.port_bindings.is_empty());
        assert!(spec.network.is_none());
        assert!(spec.restart_policy.is_none());
        assert!(spec.cmd.is_empty());
    }

    #[test]
    fn container_spec_port_boundary_values() {
        let spec = ProxyContainerSpec {
            name: "t".into(),
            image: "i".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![(0, 0, String::new()), (65535, 65535, "udp".into())],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        assert_eq!(spec.port_bindings[0].0, 0);
        assert_eq!(spec.port_bindings[1].1, 65535);
    }

    // ── ProxyLabelInput ───────────────────────────────────────────────────

    #[test]
    fn label_input_construction() {
        let input = ProxyLabelInput {
            app_name: "myapp".into(),
            domain: "example.com".into(),
            port: 3000,
            https: true,
        };
        assert_eq!(input.app_name, "myapp");
        assert_eq!(input.domain, "example.com");
        assert_eq!(input.port, 3000);
        assert!(input.https);
    }

    #[test]
    fn label_input_https_false() {
        let input = ProxyLabelInput {
            app_name: "a".into(),
            domain: "d".into(),
            port: 8080,
            https: false,
        };
        assert!(!input.https);
    }

    #[test]
    fn label_input_clone() {
        let input = ProxyLabelInput {
            app_name: "a".into(),
            domain: "d".into(),
            port: 80,
            https: true,
        };
        let cloned = input.clone();
        assert_eq!(cloned.port, input.port);
    }

    #[test]
    fn label_input_debug() {
        let input = ProxyLabelInput {
            app_name: "testapp".into(),
            domain: "test.dev".into(),
            port: 443,
            https: true,
        };
        let dbg = format!("{input:?}");
        assert!(dbg.contains("testapp"));
        assert!(dbg.contains("test.dev"));
    }

    #[test]
    fn label_input_empty_strings() {
        let input = ProxyLabelInput {
            app_name: String::new(),
            domain: String::new(),
            port: 0,
            https: false,
        };
        assert!(input.app_name.is_empty());
        assert!(input.domain.is_empty());
        assert_eq!(input.port, 0);
    }

    // ── ProxyAppConfig ────────────────────────────────────────────────────

    #[test]
    fn app_config_construction() {
        let config = ProxyAppConfig {
            domains: vec!["example.com".into(), "www.example.com".into()],
            port: 8080,
            https: true,
        };
        assert_eq!(config.domains.len(), 2);
        assert_eq!(config.domains[0], "example.com");
        assert_eq!(config.port, 8080);
        assert!(config.https);
    }

    #[test]
    fn app_config_single_domain() {
        let config = ProxyAppConfig {
            domains: vec!["app.dev".into()],
            port: 3000,
            https: false,
        };
        assert_eq!(config.domains.len(), 1);
        assert!(!config.https);
    }

    #[test]
    fn app_config_empty_domains() {
        let config = ProxyAppConfig {
            domains: vec![],
            port: 0,
            https: false,
        };
        assert!(config.domains.is_empty());
        assert_eq!(config.port, 0);
    }

    #[test]
    fn app_config_clone() {
        let config = ProxyAppConfig {
            domains: vec!["a.com".into()],
            port: 443,
            https: true,
        };
        let cloned = config.clone();
        assert_eq!(cloned.domains, config.domains);
    }

    #[test]
    fn app_config_debug() {
        let config = ProxyAppConfig {
            domains: vec!["x.io".into()],
            port: 9090,
            https: true,
        };
        let dbg = format!("{config:?}");
        assert!(dbg.contains("x.io"));
    }

    #[test]
    fn app_config_port_boundary() {
        let config = ProxyAppConfig {
            domains: vec![],
            port: 65535,
            https: false,
        };
        assert_eq!(config.port, 65535);
    }

    // ── ReverseProxy trait object ─────────────────────────────────────────

    // A minimal mock implementation for trait-object tests.
    struct MockProxy;

    impl ReverseProxy for MockProxy {
        fn proxy_type(&self) -> ProxyType {
            ProxyType::Traefik
        }
        fn container_name(&self) -> &'static str {
            "mock-proxy"
        }
        fn generate_labels(&self, _input: &ProxyLabelInput) -> HashMap<String, String> {
            HashMap::new()
        }
        fn write_initial_config(&self, _base_path: &Path) -> Result<(), ProxyError> {
            Ok(())
        }
        fn container_spec(&self, _base_path: &Path, _network_name: &str) -> ProxyContainerSpec {
            ProxyContainerSpec {
                name: "mock".into(),
                image: "mock:latest".into(),
                env: HashMap::new(),
                labels: HashMap::new(),
                binds: vec![],
                port_bindings: vec![],
                network: None,
                restart_policy: None,
                cmd: vec![],
            }
        }
        fn write_app_config(
            &self,
            _base_path: &Path,
            _app_name: &str,
            _config: &ProxyAppConfig,
        ) -> Result<(), ProxyError> {
            Ok(())
        }
        fn remove_app_config(&self, _base_path: &Path, _app_name: &str) -> Result<(), ProxyError> {
            Ok(())
        }
    }

    #[test]
    fn trait_object_boxed() {
        let proxy: Box<dyn ReverseProxy> = Box::new(MockProxy);
        assert_eq!(proxy.proxy_type(), ProxyType::Traefik);
        assert_eq!(proxy.container_name(), "mock-proxy");
    }

    #[test]
    fn trait_object_generate_labels_empty() {
        let proxy = MockProxy;
        let input = ProxyLabelInput {
            app_name: "test".into(),
            domain: "test.com".into(),
            port: 80,
            https: true,
        };
        let labels = proxy.generate_labels(&input);
        assert!(labels.is_empty());
    }

    #[test]
    fn trait_object_container_spec() {
        let proxy = MockProxy;
        let spec = proxy.container_spec(Path::new("/tmp"), "net");
        assert_eq!(spec.name, "mock");
        assert_eq!(spec.image, "mock:latest");
    }

    #[test]
    fn trait_object_write_initial_config_ok() {
        let proxy = MockProxy;
        assert!(proxy.write_initial_config(Path::new("/tmp")).is_ok());
    }

    #[test]
    fn trait_object_write_app_config_ok() {
        let proxy = MockProxy;
        let config = ProxyAppConfig {
            domains: vec!["a.com".into()],
            port: 80,
            https: true,
        };
        assert!(proxy.write_app_config(Path::new("/tmp"), "app", &config).is_ok());
    }

    #[test]
    fn trait_object_remove_app_config_ok() {
        let proxy = MockProxy;
        assert!(proxy.remove_app_config(Path::new("/tmp"), "app").is_ok());
    }

    // ── Module-level re-export ────────────────────────────────────────────

    #[test]
    fn proxy_error_reexport() {
        use crate::ProxyError;
        let err = ProxyError::Yaml("re-export works".into());
        let msg = format!("{err}");
        assert!(msg.contains("re-export works"));
    }
}
