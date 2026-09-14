//! Traefik directory initialization and default configuration.
//!
//! Creates the required directory layout for Traefik's file provider and
//! writes the default dynamic and static configuration files.

// J-39 (run 6): the blanket `clippy::cognitive_complexity` allow was removed
// from this list; the one function that genuinely exceeds the threshold
// carries a targeted, reasoned `#[expect]` at its definition instead.
#![allow(
    clippy::missing_errors_doc,
    clippy::doc_markdown,
    clippy::missing_const_for_fn,
    clippy::if_not_else,
    clippy::default_trait_access
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::error::TraefikError;
use crate::reader::config_exists;
use crate::writer::write_raw_config;

// ---------------------------------------------------------------------------
// Directory structure
// ---------------------------------------------------------------------------

/// Known sub-directories created under the Traefik base path.
const DIR_NAMES: &[&str] = &["dynamic", "acme"];

/// Standard Traefik port constants.
pub mod ports {
    /// Default HTTP port.
    pub const HTTP: u16 = 80;
    /// Default HTTPS port.
    pub const HTTPS: u16 = 443;
    /// Default HTTP/3 port (UDP).
    pub const HTTP3: u16 = 443;
}

// ---------------------------------------------------------------------------
// Static (main) Traefik config
// ---------------------------------------------------------------------------

/// Representation of the main `traefik.yml` static configuration.
///
/// This is a subset of the full static config focused on the fields that
/// OXploy manages.  Serialize as YAML and mount into the Traefik container.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainTraefikConfig {
    /// Global settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<MainGlobal>,
    /// Provider configuration.
    pub providers: MainProviders,
    /// Entrypoint definitions.
    pub entry_points: HashMap<String, MainEntryPoint>,
    /// API / dashboard settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<MainApi>,
    /// Certificate resolver definitions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificates_resolvers: Option<HashMap<String, MainCertResolver>>,
}

/// Global Traefik settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainGlobal {
    /// Whether to send anonymous usage data to Traefik.
    #[serde(default = "default_false")]
    pub send_anonymous_usage: bool,
}

fn default_false() -> bool {
    false
}

/// Traefik provider configuration (Docker, Swarm, File).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainProviders {
    /// Docker provider settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<DockerProvider>,
    /// Swarm mode provider settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<SwarmProvider>,
    /// File provider settings.
    pub file: FileProvider,
}

/// Docker provider configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DockerProvider {
    /// Whether to expose containers by default.
    #[serde(default = "default_false")]
    pub exposed_by_default: bool,
    /// Whether to watch for Docker events.
    #[serde(default = "default_true")]
    pub watch: bool,
    /// Docker network to use for routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// Default routing rule for containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_rule: Option<String>,
}

/// Docker Swarm provider configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SwarmProvider {
    /// Whether to expose Swarm services by default.
    #[serde(default = "default_false")]
    pub exposed_by_default: bool,
    /// Whether to watch for Swarm events.
    #[serde(default = "default_true")]
    pub watch: bool,
}

fn default_true() -> bool {
    true
}

/// File provider configuration for dynamic config files.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileProvider {
    /// Directory containing dynamic configuration files.
    pub directory: String,
    /// Whether to watch the directory for changes.
    #[serde(default = "default_true")]
    pub watch: bool,
}

/// Traefik entry point configuration (e.g., web, websecure).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainEntryPoint {
    /// Address the entry point listens on (e.g., ":443").
    pub address: String,
    /// HTTP/3 (QUIC) configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http3: Option<MainHttp3>,
    /// HTTP-specific configuration (TLS settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<MainHttp>,
}

/// HTTP/3 (QUIC) advertisement settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainHttp3 {
    /// Port to advertise for HTTP/3 connections.
    pub advertised_port: u16,
}

/// HTTP-level configuration for an entry point.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainHttp {
    /// TLS configuration for this HTTP entry point.
    pub tls: MainTls,
}

/// TLS configuration for an entry point.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainTls {
    /// Name of the certificate resolver to use.
    pub cert_resolver: String,
}

/// Traefik API / dashboard configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainApi {
    /// Whether to enable the insecure (non-authenticated) API endpoint.
    #[serde(default = "default_true")]
    pub insecure: bool,
}

/// Certificate resolver configuration (e.g., Let's Encrypt).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainCertResolver {
    /// ACME configuration for automatic certificate management.
    pub acme: MainAcme,
}

/// ACME (Let's Encrypt) configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainAcme {
    /// Email address for ACME account registration.
    pub email: String,
    /// File path for ACME certificate storage.
    pub storage: String,
    /// HTTP-01 challenge configuration.
    pub http_challenge: MainHttpChallenge,
}

/// HTTP-01 challenge configuration for ACME.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MainHttpChallenge {
    /// Entry point name used for HTTP-01 challenges (typically "web").
    pub entry_point: String,
}

// ---------------------------------------------------------------------------
// Default config builders
// ---------------------------------------------------------------------------

/// Build the default production main Traefik config for Traefik v3.
///
/// Returns a YAML string with correct v3 field names. Every path EMBEDDED in
/// this YAML is a CONTAINER-side path: the file is written to the host-side
/// `base_path/traefik.yml` but read by the Traefik container, which bind-mounts
/// `base_path` at [`crate::TRAEFIK_CONTAINER_CONFIG_DIR`]. Writing the host
/// `base_path` here would point the file provider (and acme storage) at a
/// directory that does not exist inside the container whenever `base_path` is
/// not the default `/etc/oxploy/traefik`, silently disabling all dynamic
/// config. Host-side paths are used only for the host-side file writes in
/// [`setup_traefik`]/[`setup_traefik_sync`].
#[must_use]
pub fn default_main_config_yaml() -> String {
    let dynamic_dir = format!("{}/dynamic", crate::TRAEFIK_CONTAINER_CONFIG_DIR);
    let acme_storage = format!("{dynamic_dir}/acme.json");
    // OQ1 fix (run 6): `providers.docker.network` tells Traefik which network
    // to resolve docker-provider backends on. Application containers attach
    // to the `dokploy-network` overlay (see
    // `oxploy_domain::compose::DOKPLOY_NETWORK`); pointing this at the
    // infra-created `oxploy-network` made Traefik unable to reach any
    // docker-discovered backend.
    let network = oxploy_domain::compose::DOKPLOY_NETWORK;

    format!(
        r#"providers:
  docker:
    exposedByDefault: false
    watch: true
    network: {network}
  file:
    directory: {dynamic_dir}
    watch: true

entryPoints:
  web:
    address: ":80"
  websecure:
    address: ":443"
    http3:
      advertisedPort: 443
    http:
      tls:
        certResolver: letsencrypt

api:
  insecure: true

certificatesResolvers:
  letsencrypt:
    acme:
      email: admin@oxploy.local
      storage: {acme_storage}
      httpChallenge:
        entryPoint: web
"#
    )
}

/// Build the default middlewares dynamic config.
///
/// Creates a `redirect-to-https` middleware for HTTP -> HTTPS redirects.
#[must_use]
pub fn default_middlewares_yaml() -> String {
    let mut config: serde_yaml::Value = serde_yaml::from_str("{}").unwrap_or_default();
    let http = config.as_mapping_mut().and_then(|m| {
        m.entry("http".into())
            .or_insert_with(|| serde_yaml::Value::Mapping(Default::default()))
            .as_mapping_mut()
    });

    if let Some(http) = http {
        let Some(middlewares) = http
            .entry("middlewares".into())
            .or_insert_with(|| serde_yaml::Value::Mapping(Default::default()))
            .as_mapping_mut()
        else {
            tracing::warn!("failed to create middlewares mapping in default config");
            return serde_yaml::to_string(&config).unwrap_or_default();
        };

        let redirect = serde_yaml::to_value(serde_json::json!({
            "redirectScheme": {
                "scheme": "https",
                "permanent": true,
            }
        }))
        .unwrap_or_default();

        middlewares.insert("redirect-to-https".into(), redirect);
    }

    serde_yaml::to_string(&config).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

/// Ensure that the Traefik directory layout and default config files exist.
///
/// This function is idempotent: it will skip creating files that already
/// exist, but will always ensure directories are present.
///
/// # Directory layout
///
/// ```text
/// base_path/
///   traefik.yml          # main (static) Traefik config
///   dynamic/             # file-provider directory
///     middlewares.yml     # default redirect-to-https middleware
///     acme.json           # Let's Encrypt state (created empty if missing)
///   acme/                # additional ACME data directory
/// ```
#[instrument(fields(base_path = %base_path.display()))]
pub async fn setup_traefik(base_path: &Path) -> Result<(), TraefikError> {
    info!("setting up Traefik directories under {}", base_path.display());

    // 1. Create directory structure.
    let dirs: Vec<PathBuf> = DIR_NAMES.iter().map(|name| base_path.join(name)).collect();

    for dir in &dirs {
        tokio::fs::create_dir_all(dir).await?;
        info!("created directory: {}", dir.display());
    }

    // 2. Write main traefik.yml if it does not exist.
    let main_config_path = base_path.join("traefik.yml");
    if config_exists(&main_config_path) {
        info!("main config already exists: {}", main_config_path.display());
    } else {
        // Guard against a directory occupying the config path.
        if main_config_path.is_dir() {
            warn!("removing directory at {} (expected file)", main_config_path.display());
            tokio::fs::remove_dir_all(&main_config_path).await?;
        }
        let yaml = default_main_config_yaml();
        write_raw_config(&main_config_path, yaml.as_bytes())?;
        info!("wrote main config: {}", main_config_path.display());
    }

    // 3. Write default middlewares if they don't exist.
    let dynamic_dir = base_path.join("dynamic");
    let middlewares_path = dynamic_dir.join("middlewares.yml");
    if config_exists(&middlewares_path) {
        info!("middlewares already exist: {}", middlewares_path.display());
    } else {
        let yaml = default_middlewares_yaml();
        write_raw_config(&middlewares_path, yaml.as_bytes())?;
        info!("wrote default middlewares: {}", middlewares_path.display());
    }

    // 4. Ensure acme.json exists with restrictive permissions.
    let acme_path = dynamic_dir.join("acme.json");
    if config_exists(&acme_path) {
        info!("acme.json already exists: {}", acme_path.display());
        // Ensure permissions are correct even if file already existed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            if let Err(e) = tokio::fs::set_permissions(&acme_path, perms).await {
                warn!("could not set permissions on acme.json: {e}");
            }
        }
    } else {
        tokio::fs::write(&acme_path, "{}").await?;
        // chmod 600: owner read/write only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            tokio::fs::set_permissions(&acme_path, perms).await?;
        }
        info!("created acme.json: {}", acme_path.display());
    }

    info!("Traefik setup complete");
    Ok(())
}

/// Synchronous version of [`setup_traefik`].
///
/// Performs the same directory initialization and config writing, but uses
/// blocking I/O.
// J-39 (run 6): the file-level cognitive_complexity allow is gone. This
// function is the single remaining hot spot (measured 63 against a threshold
// of 25): it is a strictly ordered, idempotent bootstrap sequence (ensure
// dirs → ensure static traefik.yml → ensure dynamic configs → ensure acme
// material) where every step legitimately branches on inspect/exists checks.
// Splitting it would scatter one linear provisioning flow across helpers
// without removing any real branch, so the threshold exceedance carries a
// targeted, reasoned expectation instead.
#[expect(
    clippy::cognitive_complexity,
    reason = "linear idempotent bootstrap sequence; branching is inherent, see comment"
)]
#[instrument(fields(base_path = %base_path.display()))]
pub fn setup_traefik_sync(base_path: &Path) -> Result<(), TraefikError> {
    info!("setting up Traefik directories under {}", base_path.display());

    for name in DIR_NAMES {
        let dir = base_path.join(name);
        std::fs::create_dir_all(&dir)?;
        info!("created directory: {}", dir.display());
    }

    let main_config_path = base_path.join("traefik.yml");
    if !config_exists(&main_config_path) {
        if main_config_path.is_dir() {
            warn!("removing directory at {} (expected file)", main_config_path.display());
            std::fs::remove_dir_all(&main_config_path)?;
        }
        let yaml = default_main_config_yaml();
        write_raw_config(&main_config_path, yaml.as_bytes())?;
        info!("wrote main config: {}", main_config_path.display());
    }

    let dynamic_dir = base_path.join("dynamic");
    let middlewares_path = dynamic_dir.join("middlewares.yml");
    if !config_exists(&middlewares_path) {
        let yaml = default_middlewares_yaml();
        write_raw_config(&middlewares_path, yaml.as_bytes())?;
        info!("wrote default middlewares: {}", middlewares_path.display());
    }

    let acme_path = dynamic_dir.join("acme.json");
    if !config_exists(&acme_path) {
        std::fs::write(&acme_path, "{}")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&acme_path, perms)?;
        }
        info!("created acme.json: {}", acme_path.display());
    }

    info!("Traefik setup complete");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn default_main_config_serializes() {
        let yaml = default_main_config_yaml();
        assert!(yaml.contains("web"));
        assert!(yaml.contains("websecure"));
        assert!(yaml.contains("letsencrypt"));
    }

    #[test]
    fn default_main_config_embeds_container_side_paths() {
        // The file-provider directory and acme storage must resolve INSIDE
        // the container (host {data_dir}/traefik is bind-mounted at the
        // container config dir), never the host-side base path.
        let yaml = default_main_config_yaml();
        let dynamic_dir = format!("{}/dynamic", crate::TRAEFIK_CONTAINER_CONFIG_DIR);
        assert!(yaml.contains(&format!("directory: {dynamic_dir}")));
        assert!(yaml.contains(&format!("storage: {dynamic_dir}/acme.json")));
    }

    #[test]
    fn default_main_config_provider_network_is_dokploy_network() {
        // OQ1 (run 6): docker-provider backends resolve on the overlay the
        // application containers actually attach to. The generated
        // `providers.docker.network` must never regress to the nonexistent
        // `oxploy-network`.
        let yaml = default_main_config_yaml();
        let network_line = format!("network: {}", oxploy_domain::compose::DOKPLOY_NETWORK);
        assert!(yaml.contains(&network_line), "providers.docker.network must be '{network_line}'");
        assert!(!yaml.contains("network: oxploy-network"));
    }

    #[test]
    fn default_middlewares_contains_redirect() {
        let yaml = default_middlewares_yaml();
        assert!(yaml.contains("redirect-to-https"));
        assert!(yaml.contains("redirectScheme"));
    }

    #[tokio::test]
    async fn setup_creates_all_dirs_and_files() {
        let dir = tempfile::tempdir().unwrap();
        setup_traefik(dir.path()).await.unwrap();

        assert!(dir.path().join("traefik.yml").exists());
        assert!(dir.path().join("dynamic").is_dir());
        assert!(dir.path().join("dynamic/middlewares.yml").exists());
        assert!(dir.path().join("dynamic/acme.json").exists());
        assert!(dir.path().join("acme").is_dir());
    }

    #[tokio::test]
    async fn setup_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        setup_traefik(dir.path()).await.unwrap();
        setup_traefik(dir.path()).await.unwrap();

        assert!(dir.path().join("traefik.yml").exists());
    }

    #[test]
    fn setup_sync_works() {
        let dir = tempfile::tempdir().unwrap();
        setup_traefik_sync(dir.path()).unwrap();

        assert!(dir.path().join("traefik.yml").exists());
        assert!(dir.path().join("dynamic").is_dir());
        assert!(dir.path().join("dynamic/middlewares.yml").exists());
        assert!(dir.path().join("dynamic/acme.json").exists());
    }
}
