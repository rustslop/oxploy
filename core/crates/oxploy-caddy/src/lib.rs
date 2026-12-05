//! Caddy reverse proxy implementation for Oxploy.
//!
//! Implements the [`ReverseProxy`] trait from `oxploy-proxy` using Caddy as
//! the reverse proxy. Routing is file-based via Caddyfile snippets rather
//! than Docker labels.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod error;
pub mod routes;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use oxploy_proxy::{
    ProxyAppConfig, ProxyAppRoutes, ProxyContainerSpec, ProxyError, ProxyInitialConfig,
    ProxyInitialFile, ProxyLabelInput, ProxyType, ReverseProxy,
};
use std::fmt::Write as _;
use tracing::{debug, info};

/// Caddy reverse proxy implementation.
#[derive(Debug, Clone)]
pub struct CaddyProxy {
    /// Caddy container image.
    pub image: String,
}

/// The site files, under the data dir of the server, which the main Caddyfile
/// imports.
const SITES_DIRECTORY: &str = "caddy/sites";

/// Where Caddy keeps the certificates it manages, under the data dir.
const DATA_DIRECTORY: &str = "caddy/data";

/// The main Caddyfile, under the data dir.
const MAIN_CADDYFILE: &str = "caddy/Caddyfile";

impl Default for CaddyProxy {
    fn default() -> Self {
        Self { image: "caddy:2-alpine".to_owned() }
    }
}

impl ReverseProxy for CaddyProxy {
    fn proxy_type(&self) -> ProxyType {
        ProxyType::Caddy
    }

    fn container_name(&self) -> &'static str {
        "oxploy-caddy"
    }

    fn generate_labels(&self, _input: &ProxyLabelInput) -> HashMap<String, String> {
        // Caddy uses file-based routing (Caddyfile snippets), not Docker labels.
        HashMap::from([
            ("com.oxploy.proxy".to_owned(), "caddy".to_owned()),
            ("com.oxploy.managed".to_owned(), "true".to_owned()),
        ])
    }

    fn write_initial_config(&self, base_path: &Path) -> Result<(), ProxyError> {
        for directory in [SITES_DIRECTORY, DATA_DIRECTORY] {
            std::fs::create_dir_all(base_path.join(directory)).map_err(ProxyError::Io)?;
        }

        // The admin API stays on the container's own loopback: `caddy reload`
        // goes through it after a site file is written, and the port is
        // never published. On-demand TLS asks the panel first (DOM-016).
        let path = base_path.join(MAIN_CADDYFILE);
        let existing = std::fs::read(&path).ok();
        let content = first_caddyfile(existing.as_deref(), &oxploy_proxy::on_demand_ask_url());
        if existing.as_deref() == Some(content.as_slice()) {
            debug!("Caddyfile already exists");
            return Ok(());
        }
        atomic_write(&path, &content)?;
        info!(rewritten = existing.is_some(), "wrote main Caddyfile");

        Ok(())
    }

    fn initial_config(&self) -> ProxyInitialConfig {
        ProxyInitialConfig {
            directories: [SITES_DIRECTORY, DATA_DIRECTORY].into_iter().map(PathBuf::from).collect(),
            files: vec![ProxyInitialFile {
                path: PathBuf::from(MAIN_CADDYFILE),
                content: first_caddyfile(None, &oxploy_proxy::on_demand_ask_url()),
                mode: None,
                replace_existing: Some(|existing| {
                    Some(first_caddyfile(Some(existing), &oxploy_proxy::on_demand_ask_url()))
                }),
            }],
        }
    }

    fn container_spec(&self, base_path: &Path, network_name: &str) -> ProxyContainerSpec {
        let caddy_dir = base_path.join("caddy").to_string_lossy().to_string();
        let data_dir = base_path.join(DATA_DIRECTORY).to_string_lossy().to_string();
        // The uploaded certificates a domain names (PRX-023), read-only.
        let certificates =
            base_path.join("traefik").join("certificates").to_string_lossy().to_string();

        ProxyContainerSpec {
            name: self.container_name().to_owned(),
            image: self.image.clone(),
            env: HashMap::new(),
            labels: HashMap::from([
                ("com.oxploy.managed".to_owned(), "true".to_owned()),
                ("com.oxploy.proxy".to_owned(), "caddy".to_owned()),
            ]),
            binds: vec![
                format!("{caddy_dir}:/etc/caddy:rw"),
                format!("{data_dir}:/data:rw"),
                format!("{certificates}:{}:ro", routes::CONTAINER_CERTIFICATES_DIR),
            ],
            port_bindings: vec![
                (80, 80, "tcp".to_owned()),
                (443, 443, "tcp".to_owned()),
                (443, 443, "udp".to_owned()),
            ],
            network: Some(network_name.to_owned()),
            restart_policy: Some("always".to_owned()),
            cmd: vec![],
        }
    }

    fn write_app_config(
        &self,
        base_path: &Path,
        app_name: &str,
        config: &ProxyAppConfig,
    ) -> Result<(), ProxyError> {
        let sites_dir = base_path.join("caddy/sites");
        std::fs::create_dir_all(&sites_dir).map_err(ProxyError::Io)?;

        let domains = if config.domains.is_empty() {
            return Err(ProxyError::InvalidConfig("At least one domain is required".to_owned()));
        } else {
            config.domains.join(", ")
        };

        let mut content = format!("{domains} {{\n");
        let _ = writeln!(content, "    reverse_proxy {app_name}:{}", config.port);

        if config.https {
            // Caddy auto-HTTPS by default — no extra config needed.
        } else {
            content.push_str("    tls internal\n");
        }

        content.push_str("}\n");

        let path = sites_dir.join(format!("{app_name}.caddy"));
        atomic_write(&path, content.as_bytes())?;
        info!(app = app_name, "wrote Caddy site config");

        Ok(())
    }

    fn remove_app_config(&self, base_path: &Path, app_name: &str) -> Result<(), ProxyError> {
        let path = base_path.join("caddy/sites").join(format!("{app_name}.caddy"));
        match std::fs::remove_file(&path) {
            Ok(()) => {
                debug!(app = app_name, "removed Caddy site config");
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ProxyError::Io(e)),
        }
    }

    fn capabilities(&self) -> &'static oxploy_proxy::ProxyCapabilities {
        &oxploy_proxy::ProxyCapabilities::CADDY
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

    fn reload_command(&self) -> Option<String> {
        Some(routes::RELOAD_COMMAND.to_owned())
    }

    fn probe_command(&self) -> Option<String> {
        Some(routes::PROBE_COMMAND.to_owned())
    }
}

/// The main Caddyfile Oxploy writes: the admin API on the container's own
/// loopback, the ask endpoint of on-demand TLS (DOM-016), and the site files.
#[must_use]
pub fn main_caddyfile(ask_url: &str) -> String {
    format!(
        "{{\n    admin 127.0.0.1:2019\n    on_demand_tls {{\n        ask {ask_url}\n    }}\n}}\n\nimport sites/*.caddy\n"
    )
}

/// The main Caddyfile as the first config leaves it (PRX-025).
///
/// Where none is there, it is the one Oxploy writes. One that keeps the admin
/// API off is replaced, since `caddy reload` goes through it. One written
/// before on-demand TLS keeps what it has, an admin's edits included, and
/// gains the ask endpoint, without which Caddy would get a certificate for
/// any name pointed at the server. One that already asks is left as it is.
#[must_use]
pub fn first_caddyfile(existing: Option<&[u8]>, ask_url: &str) -> Vec<u8> {
    let Some(existing) = existing.and_then(|bytes| std::str::from_utf8(bytes).ok()) else {
        return main_caddyfile(ask_url).into_bytes();
    };
    if existing.contains("admin off") {
        return main_caddyfile(ask_url).into_bytes();
    }
    if existing.contains("on_demand_tls") {
        return existing.as_bytes().to_vec();
    }
    with_on_demand(existing, ask_url).into_bytes()
}

/// A Caddyfile that predates on-demand TLS, with the ask endpoint added to
/// its global options. Everything it had, an admin's edits included, stays.
#[must_use]
pub fn with_on_demand(existing: &str, ask_url: &str) -> String {
    let block = format!("    on_demand_tls {{\n        ask {ask_url}\n    }}\n");
    if existing.trim_start().starts_with('{')
        && let Some(end) = existing.lines().position(|line| line.trim() == "}")
    {
        let mut out = String::with_capacity(existing.len() + block.len());
        for (n, line) in existing.lines().enumerate() {
            if n == end {
                out.push_str(&block);
            }
            out.push_str(line);
            out.push('\n');
        }
        return out;
    }
    format!("{{\n{block}}}\n\n{existing}")
}

/// Atomic write — temp file + rename, same pattern as traefik crate.
fn atomic_write(path: &Path, content: &[u8]) -> Result<(), ProxyError> {
    use std::io::Write;

    let parent = path.parent().ok_or_else(|| {
        ProxyError::InvalidConfig(format!("no parent directory for {}", path.display()))
    })?;

    let mut tmp = tempfile::Builder::new()
        .prefix(".oxploy-caddy-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(ProxyError::Io)?;

    tmp.write_all(content).map_err(ProxyError::Io)?;
    tmp.flush().map_err(ProxyError::Io)?;

    let tmp_path = tmp.into_temp_path();
    tmp_path.persist(path).map_err(|e| ProxyError::Io(e.error))?;

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn caddy_proxy_type() {
        let proxy = CaddyProxy::default();
        assert_eq!(proxy.proxy_type(), ProxyType::Caddy);
        assert_eq!(proxy.container_name(), "oxploy-caddy");
    }

    #[test]
    fn caddy_labels_are_minimal() {
        let proxy = CaddyProxy::default();
        let input = ProxyLabelInput {
            app_name: "test".to_owned(),
            domain: "test.com".to_owned(),
            port: 3000,
            https: true,
        };
        let labels = proxy.generate_labels(&input);
        assert_eq!(labels.get("com.oxploy.proxy").unwrap(), "caddy");
    }

    #[test]
    fn write_initial_config_creates_dirs_and_caddyfile() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        assert!(dir.path().join("caddy/Caddyfile").exists());
        assert!(dir.path().join("caddy/sites").is_dir());
        assert!(dir.path().join("caddy/data").is_dir());
        assert!(dir.path().join("caddy/Caddyfile").exists());

        let content = std::fs::read_to_string(dir.path().join("caddy/Caddyfile")).unwrap();
        assert!(content.contains("import sites/*.caddy"));
    }

    #[test]
    fn write_initial_config_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();
        proxy.write_initial_config(dir.path()).unwrap();

        // Content should be unchanged
        let content = std::fs::read_to_string(dir.path().join("caddy/Caddyfile")).unwrap();
        assert!(content.contains("import sites/*.caddy"));
    }

    #[test]
    fn write_app_config_creates_site_file() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["app.example.com".to_owned()], port: 3000, https: true };
        proxy.write_app_config(dir.path(), "myapp", &config).unwrap();

        let path = dir.path().join("caddy/sites/myapp.caddy");
        assert!(path.exists());

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("app.example.com"));
        assert!(content.contains("reverse_proxy myapp:3000"));
        // HTTPS = no "tls internal" line
        assert!(!content.contains("tls internal"));
    }

    #[test]
    fn write_app_config_http_only() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["dev.local".to_owned()], port: 8080, https: false };
        proxy.write_app_config(dir.path(), "devapp", &config).unwrap();

        let content = std::fs::read_to_string(dir.path().join("caddy/sites/devapp.caddy")).unwrap();
        assert!(content.contains("tls internal"));
    }

    #[test]
    fn remove_app_config_deletes_file() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["rm.local".to_owned()], port: 3000, https: false };
        proxy.write_app_config(dir.path(), "rmme", &config).unwrap();
        assert!(dir.path().join("caddy/sites/rmme.caddy").exists());

        proxy.remove_app_config(dir.path(), "rmme").unwrap();
        assert!(!dir.path().join("caddy/sites/rmme.caddy").exists());
    }

    #[test]
    fn remove_nonexistent_app_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.remove_app_config(dir.path(), "ghost").unwrap();
    }

    #[test]
    fn container_spec_has_correct_ports() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        let spec = proxy.container_spec(dir.path(), "oxploy-network");

        assert_eq!(spec.image, "caddy:2-alpine");
        assert_eq!(spec.name, "oxploy-caddy");
        assert_eq!(spec.port_bindings.len(), 3);
        assert!(spec.binds.iter().any(|b| b.contains("/etc/caddy")));
        assert!(
            !spec.binds.iter().any(|b| b.contains("docker.sock")),
            "Caddy should not mount docker.sock"
        );
    }
}
