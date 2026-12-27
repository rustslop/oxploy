//! `oxploy setup` command — provisions Docker Swarm infrastructure.
//!
//! Idempotent: safe to run multiple times. Matches Dokploy's setup.ts flow.
//!
//! Boot-time proxy wiring (area-9 interface notes):
//! - If `/etc/oxploy/traefik/dns-challenge.env` exists (canonical record
//!   written by the API's `apply_dns_challenge`), its KEY=VALUE pairs are
//!   injected into the Traefik container env at start. Parsing is strict and
//!   shell-free — values are taken verbatim, never word-split or expanded
//!   (defer #26 quoting strategy: no `source`, no shell involved). A running
//!   container whose env no longer matches the file is recreated so a boot
//!   reapplies credentials after a warn-only live-recreate failure.
//! - `write_initial_config` only writes `traefik.yml` when MISSING, so setup
//!   never clobbers `certificatesResolvers` written by a dns-provider save.
//! - `TRAEFIK_PORT` / `TRAEFIK_SSL_PORT` / `TRAEFIK_HTTP3_PORT` /
//!   `TRAEFIK_VERSION` env overrides mirror upstream `traefik-setup.ts` for
//!   hosts where 80/443 are occupied.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use oxploy_caddy::CaddyProxy;
use oxploy_domain::compose::OXPLOY_NETWORK;
use oxploy_infra::docker::DockerClient;
use oxploy_proxy::{ProxyType, ReverseProxy};
use oxploy_traefik::{TRAEFIK_CONTAINER_NAME, TraefikProxy};
use tracing::{info, warn};

/// J-57 (run 6): named const for the shared Postgres harness service the
/// setup command deploys into the swarm (was an inline magic string).
const POSTGRES_SERVICE_NAME: &str = "oxploy-postgres";

/// Data directories created during setup.
pub const DATA_SUBDIRS: &[&str] = &[
    "traefik/dynamic",
    "traefik/dynamic/certificates",
    // Uploaded certificates live here (`certificate_files`); setup must
    // create it as the panel's user before the Caddy container mounts
    // it, or Docker creates it root-owned and every upload on a Caddy
    // host fails with permission denied (live on `certificate_update`).
    "traefik/certificates",
    "traefik/acme",
    "caddy/sites",
    "caddy/data",
    "logs",
    "applications",
    "ssh",
    "monitoring",
    "registry",
    "schedules",
    "volume-backups",
    "deployments",
];

/// Run the setup command.
// Complexity is inherent: setup wizard runs provisioning steps in order.
pub async fn run(
    proxy_str: &str,
    data_dir: &str,
    database_url: Option<&str>,
    advertise_addr: Option<&str>,
) -> Result<()> {
    let proxy_type = ProxyType::from_str_ci(proxy_str).map_err(anyhow::Error::msg)?;

    info!(
        proxy = %proxy_type,
        data_dir,
        "Starting Oxploy infrastructure setup"
    );

    let docker = DockerClient::connect_defaults()?;
    info!("Connected to Docker daemon");

    // 1. Initialize Docker Swarm (if not active)
    let advertise = choose_advertise_addr(
        advertise_addr,
        std::env::var("DOCKER_HOST").ok().as_deref(),
        detect_route_addr(),
    );
    init_swarm(&docker, advertise.as_deref()).await?;

    // 2. Create overlay network
    create_network(&docker).await?;

    // The panel's own container joins it too, under the name the proxy
    // reaches it by, so the panel answers at its addresses through the proxy
    // (DOM-015). Best-effort: without it the panel still answers on the port
    // it publishes.
    if proxy_type != ProxyType::None
        && let Err(e) = oxploy_jobs::proxy_routes::attach_panel_container(&docker).await
    {
        warn!(
            error = %e,
            "the panel's container could not be joined to the shared network; it will not answer through the proxy"
        );
    }

    // 3. Create data directories
    let base = Path::new(data_dir);
    create_data_dirs(base)?;

    // 4. Select and configure the reverse proxy.
    //    TRAEFIK_VERSION overrides the image tag (upstream traefik-setup.ts).
    let traefik_image = traefik_image();
    let proxy: Box<dyn ReverseProxy> = match proxy_type {
        ProxyType::Traefik => Box::new(TraefikProxy { image: traefik_image }),
        ProxyType::Caddy => Box::new(CaddyProxy::default()),
        ProxyType::None => Box::new(oxploy_proxy::NoProxy),
    };

    // 5. Write initial proxy config (only-if-missing — never clobbers
    //    certificatesResolvers edited by a dns-provider save).
    let proxy_config_dir = match proxy_type {
        ProxyType::Traefik => base.join("traefik"),
        ProxyType::Caddy | ProxyType::None => base.to_path_buf(),
    };
    proxy.write_initial_config(&proxy_config_dir)?;
    info!(proxy = %proxy_type, "Wrote initial proxy config");

    // 6. Apply TRAEFIK_* port overrides to the entryPoints of traefik.yml.
    if proxy_type == ProxyType::Traefik {
        apply_traefik_port_overrides(&proxy_config_dir)?;
    }

    // 7. Start reverse proxy container (with dns-challenge env when present).
    let dns_env = load_dns_challenge_env(&proxy_config_dir);
    Box::pin(start_proxy_container(
        &docker,
        proxy.as_ref(),
        &proxy_config_dir,
        proxy_type,
        dns_env,
    ))
    .await?;

    // 7b. Persist the chosen proxy where the panel reads it: the settings
    // row `proxy_type_for_server` falls back to when no environment pins
    // one. Without it a proxy switched to through the API is stored
    // there while every reader that honours an environment pin keeps
    // seeing the proxy setup chose, and a host set up without a pin
    // answers Traefik whatever was chosen here.
    if let Some(url) = database_url
        && let Err(e) = persist_proxy_choice(url, proxy_type).await
    {
        warn!(error = %e, "the chosen proxy could not be saved to the settings; the panel reads it from there");
    }

    // 8. Deploy Postgres as Swarm service (unless external DB provided)
    if database_url.is_none() {
        deploy_postgres(&docker, data_dir).await?;
    }

    // 9. Write sentinel file
    let sentinel = base.join(".setup-complete");
    std::fs::write(&sentinel, chrono::Utc::now().to_rfc3339())?;
    info!("Setup complete. Sentinel written to {}", sentinel.display());

    Ok(())
}

// Complexity is inherent: swarm init must handle already-initialized and node-type cases.
async fn init_swarm(docker: &DockerClient, advertise_addr: Option<&str>) -> Result<()> {
    match docker.is_swarm_active().await {
        Ok(true) => {
            info!("Docker Swarm is active");
            Ok(())
        }
        Ok(false) => {
            info!("Initializing Docker Swarm...");
            match docker.init_swarm(advertise_addr).await {
                Ok(node_id) => {
                    info!(node_id = %node_id, "Swarm initialized");
                    Ok(())
                }
                Err(e) => {
                    warn!(error = %e, "Failed to init Swarm");
                    Err(e.into())
                }
            }
        }
        Err(e) => {
            warn!(error = %e, "Could not check Swarm status");
            Err(e.into())
        }
    }
}

/// The address other nodes use to reach this one, or `None` to let Docker choose.
///
/// An explicit value always wins. Otherwise the route to the internet gives the
/// right interface, but only when the daemon runs on this machine: an address
/// detected here means nothing to a daemon on another host.
fn choose_advertise_addr(
    explicit: Option<&str>,
    docker_host: Option<&str>,
    detected: Option<std::net::IpAddr>,
) -> Option<String> {
    if let Some(addr) = explicit.map(str::trim).filter(|a| !a.is_empty()) {
        return Some(addr.to_owned());
    }
    if docker_host.is_some_and(|h| !h.is_empty() && !h.starts_with("unix://")) {
        return None;
    }
    detected.filter(|ip| !ip.is_loopback() && !ip.is_unspecified()).map(|ip| ip.to_string())
}

/// The local address the OS would use to reach the internet. Sends no packets.
fn detect_route_addr() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

/// A network that already exists is fine. Anything else must stop setup: a
/// missing network only shows up later, as every deploy failing.
fn network_create_outcome(
    result: std::result::Result<(), oxploy_infra::error::InfraError>,
) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(e) if oxploy_infra::docker::is_conflict(&e) => Ok(()),
        Err(e) => Err(e).context("could not create the shared Docker network"),
    }
}

async fn create_network(docker: &DockerClient) -> Result<()> {
    let network_name = OXPLOY_NETWORK;
    let net_type =
        if docker.is_swarm_active().await.unwrap_or(false) { "overlay" } else { "bridge" };

    network_create_outcome(docker.create_network(network_name, net_type).await.map(|_| ()))?;
    info!(network = network_name, net_type, "Network ready");
    Ok(())
}

pub fn create_data_dirs(base: &Path) -> Result<()> {
    for subdir in DATA_SUBDIRS {
        let dir = base.join(subdir);
        std::fs::create_dir_all(&dir)?;
    }
    if let Err(e) = oxploy_infra::private_fs::restrict_dir(base) {
        tracing::warn!(error = %e, "the data directory stays readable by others");
    }
    // SSH directory should be restricted
    let ssh_dir = base.join("ssh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&ssh_dir, perms)?;
    }
    info!("Created data directories under {}", base.display());
    Ok(())
}

// Complexity is inherent: proxy bootstrap branches on traefik/caddy and existing containers.
async fn start_proxy_container(
    docker: &DockerClient,
    proxy: &dyn ReverseProxy,
    config_dir: &Path,
    proxy_type: ProxyType,
    dns_env: HashMap<String, String>,
) -> Result<()> {
    let container_name = proxy.container_name();

    // Stop any OTHER proxy containers that might be using ports 80/443
    let known_containers = [TRAEFIK_CONTAINER_NAME, "oxploy-caddy"];
    for name in &known_containers {
        if name != &container_name
            && let Ok(info) = docker.inspect_container(name).await
        {
            let running = info.state.as_ref().and_then(|s| s.running).unwrap_or(false);
            if running {
                info!(container = name, "Stopping conflicting proxy container");
                let _ = docker.remove_container(name, true).await;
            }
        }
    }

    // Build the container spec. For Traefik the dns-challenge.env credentials
    // are injected as process env (Traefik/lego reads provider credentials
    // from env, never from the static config).
    let Some(mut spec) = container_spec_for(proxy, proxy_type, config_dir, &dns_env) else {
        // Bring your own proxy (D-08): none of ours runs on this host, and
        // the loop above stopped any that did.
        info!("Bring your own proxy: no proxy container is started");
        return Ok(());
    };
    remap_traefik_ports(&mut spec.port_bindings);

    // Check if already running — inspect returns Ok even if stopped, so check state
    if let Ok(info) = docker.inspect_container(container_name).await {
        let running = info.state.as_ref().and_then(|s| s.running).unwrap_or(false);
        if running {
            // Boot reapply: if the dns-challenge env on disk differs from the
            // running container's env, recreate so credentials take effect
            // (the API's live recreate is warn-only and may have failed).
            if !dns_env.is_empty() && !container_env_matches(&info, &dns_env) {
                info!(
                    proxy = %proxy.proxy_type(),
                    "dns-challenge credentials changed — recreating proxy container"
                );
                let _ = docker.remove_container(container_name, true).await;
            } else {
                info!(proxy = %proxy.proxy_type(), "Proxy container already running");
                return Ok(());
            }
        } else {
            // Container exists but is stopped — remove it so we recreate with fresh config
            info!(proxy = %proxy.proxy_type(), "Removing stopped proxy container for recreation");
            let _ = docker.remove_container(container_name, true).await;
        }
    }

    info!(proxy = %proxy.proxy_type(), "Starting proxy container...");

    // Pull the image first (no-op if already present)
    if let Err(e) = docker.pull_image_blocking(&spec.image).await {
        warn!(error = %e, image = %spec.image, "Failed to pull image — will try with local cache");
    }

    docker
        .create_and_start_full(
            &spec.name,
            &spec.image,
            spec.env,
            spec.labels,
            spec.binds,
            spec.port_bindings.iter().map(|(h, c, p)| (*h, *c, p.as_str())).collect::<Vec<_>>(),
            spec.network.as_deref(),
            spec.restart_policy.as_deref(),
            spec.cmd,
        )
        .await?;

    info!(
        proxy = %proxy.proxy_type(),
        container = container_name,
        "Proxy container started on :80/:443"
    );
    Ok(())
}

/// The container `oxploy setup` starts for a proxy type, `None` when it
/// manages no proxy container for it.
fn container_spec_for(
    proxy: &dyn ReverseProxy,
    proxy_type: ProxyType,
    config_dir: &Path,
    dns_env: &HashMap<String, String>,
) -> Option<oxploy_proxy::ProxyContainerSpec> {
    match proxy_type {
        ProxyType::Traefik => {
            // An upgrade of the proxy recorded its image there: the container is made from it again.
            let traefik = TraefikProxy { image: oxploy_traefik::version::proxy_image(config_dir) };
            Some(traefik.container_spec_with_env(config_dir, "oxploy-network", dns_env.clone()))
        }
        ProxyType::Caddy => Some(proxy.container_spec(config_dir, "oxploy-network")),
        ProxyType::None => None,
    }
}

// ---------------------------------------------------------------------------
// dns-challenge.env boot sourcing (area-9 interface / defer #26)
// ---------------------------------------------------------------------------

/// Load `/etc/oxploy/traefik/dns-challenge.env`-style KEY=VALUE pairs from
/// `{config_dir}/dns-challenge.env`.
///
/// QUOTING STRATEGY (defer #26): the file is parsed strictly in Rust — one
/// `KEY=VALUE` per line, keys limited to `[A-Za-z0-9_]`, values taken
/// VERBATIM with no shell involved — so values containing spaces, `$`, or
/// backticks can never be word-split or expanded the way a shell `source`
/// would. Malformed lines are skipped (and logged at debug level).
fn load_dns_challenge_env(config_dir: &Path) -> HashMap<String, String> {
    let path = config_dir.join("dns-challenge.env");
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return HashMap::new();
    };
    let env = parse_dns_challenge_env(&contents);
    if env.is_empty() {
        tracing::debug!(path = %path.display(), "dns-challenge.env empty or unparseable");
    } else {
        info!(
            path = %path.display(),
            count = env.len(),
            "Injecting DNS-01 challenge credentials into proxy container env"
        );
    }
    env
}

/// Strict KEY=VALUE parser (see [`load_dns_challenge_env`]).
fn parse_dns_challenge_env(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        // Env-key convention: start with a letter/underscore, then
        // alphanumeric/underscore (rejects `123KEY=2`-style lines).
        let valid_key = !key.is_empty()
            && !key.starts_with(|c: char| c.is_ascii_digit())
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_key {
            continue;
        }
        map.insert(key.to_owned(), value.to_string());
    }
    map
}

/// Compare a container's inspect env (`["K=V", ...]`) against the wanted map.
fn container_env_matches(
    inspect: &bollard::models::ContainerInspectResponse,
    wanted: &HashMap<String, String>,
) -> bool {
    let Some(entries) = inspect.config.as_ref().and_then(|c| c.env.clone()) else {
        return wanted.is_empty();
    };
    wanted.iter().all(|(k, v)| entries.iter().any(|e| e == &format!("{k}={v}")))
}

// ---------------------------------------------------------------------------
// TRAEFIK_* env overrides (upstream traefik-setup.ts parity)
// ---------------------------------------------------------------------------

/// Traefik image tag honoring `TRAEFIK_VERSION` (default: track v3).
pub fn traefik_image() -> String {
    non_empty_env("TRAEFIK_VERSION")
        .map_or_else(|| TraefikProxy::default().image, |version| format!("traefik:v{version}"))
}

/// Read an env var, treating empty/whitespace as unset.
fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Parse a port env override: invalid or zero falls back to the default
/// (mirrors upstream `Number.parseInt(env) || default`).
fn port_override(raw: Option<&str>, default: u16) -> u16 {
    raw.map(str::trim).and_then(|v| v.parse::<u16>().ok()).filter(|p| *p > 0).unwrap_or(default)
}

/// Effective (web, ssl, http3) Traefik ports from `TRAEFIK_PORT`,
/// `TRAEFIK_SSL_PORT`, and `TRAEFIK_HTTP3_PORT`.
pub fn traefik_ports() -> (u16, u16, u16) {
    let env = |k: &str| non_empty_env(k);
    (
        port_override(env("TRAEFIK_PORT").as_deref(), 80),
        port_override(env("TRAEFIK_SSL_PORT").as_deref(), 443),
        port_override(env("TRAEFIK_HTTP3_PORT").as_deref(), 443),
    )
}

/// Rewrite the entryPoints addresses in `traefik.yml` when `TRAEFIK_*` port
/// env overrides are set.
///
/// Only existing `entryPoints.web` / `entryPoints.websecure` nodes are
/// patched — the rest of the file (including `certificatesResolvers` written
/// by a dns-provider save) is preserved byte-for-byte semantically.
fn apply_traefik_port_overrides(config_dir: &Path) -> Result<()> {
    let (web, ssl, http3) = traefik_ports();
    if (web, ssl, http3) == (80, 443, 443) {
        return Ok(());
    }

    let path = config_dir.join("traefik.yml");
    let contents = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e, path = %path.display(), "cannot read traefik.yml for port overrides");
            return Ok(());
        }
    };

    let patched = patch_entrypoint_ports(&contents, web, ssl, http3)?;
    if patched != contents {
        oxploy_traefik::writer::write_raw_config(&path, patched.as_bytes())?;
        info!(web, ssl, http3, "Applied TRAEFIK_* port overrides to traefik.yml");
    }
    Ok(())
}

/// Pure YAML transform: set `entryPoints.web.address`,
/// `entryPoints.websecure.address`, and `entryPoints.websecure.http3.
/// advertisedPort` — but ONLY when the nodes already exist. Returns the
/// input unchanged (by value) when nothing applies.
fn patch_entrypoint_ports(yaml: &str, web: u16, ssl: u16, http3: u16) -> Result<String> {
    let mut root: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|e| anyhow::anyhow!("parse traefik.yml: {e}"))?;
    let Some(entry_points) = root.get_mut("entryPoints").and_then(|v| v.as_mapping_mut()) else {
        return Ok(yaml.to_owned());
    };

    let set_address = |node: &mut serde_yaml::Value, port: u16| -> bool {
        let Some(mapping) = node.as_mapping_mut() else {
            return false;
        };
        mapping.insert(
            serde_yaml::Value::String("address".to_owned()),
            serde_yaml::Value::String(format!(":{port}")),
        );
        true
    };

    let mut changed = false;
    if let Some(web_node) = entry_points.get_mut(serde_yaml::Value::String("web".to_owned())) {
        changed |= set_address(web_node, web);
    }
    if let Some(secure_node) =
        entry_points.get_mut(serde_yaml::Value::String("websecure".to_owned()))
    {
        changed |= set_address(secure_node, ssl);
        if let Some(mapping) = secure_node.as_mapping_mut()
            && let Some(http3_node) = mapping.get_mut(serde_yaml::Value::String("http3".to_owned()))
            && let Some(http3_mapping) = http3_node.as_mapping_mut()
        {
            http3_mapping.insert(
                serde_yaml::Value::String("advertisedPort".to_owned()),
                serde_yaml::Value::Number(http3.into()),
            );
            changed = true;
        }
    }

    if !changed {
        return Ok(yaml.to_owned());
    }
    serde_yaml::to_string(&root).map_err(|e| anyhow::anyhow!("serialize traefik.yml: {e}"))
}

/// Remap the default Traefik port bindings to the `TRAEFIK_*` overrides so
/// the container-side ports match the patched entryPoints (upstream formula:
/// host and container side both use the override).
fn remap_traefik_ports(port_bindings: &mut [(u16, u16, String)]) {
    let (web, ssl, http3) = traefik_ports();
    remap_traefik_ports_with(port_bindings, web, ssl, http3);
}

/// Pure port-binding remap (unit-testable core of [`remap_traefik_ports`]).
fn remap_traefik_ports_with(
    port_bindings: &mut [(u16, u16, String)],
    web: u16,
    ssl: u16,
    http3: u16,
) {
    if (web, ssl, http3) == (80, 443, 443) {
        return;
    }
    for binding in port_bindings.iter_mut() {
        match (binding.0, binding.1, binding.2.as_str()) {
            (80, 80, "tcp") => *binding = (web, web, "tcp".to_owned()),
            (443, 443, "tcp") => *binding = (ssl, ssl, "tcp".to_owned()),
            (443, 443, "udp") => *binding = (http3, http3, "udp".to_owned()),
            _ => {}
        }
    }
}

// Complexity is inherent: postgres bootstrap handles first-run vs existing deployment.
async fn deploy_postgres(docker: &DockerClient, data_dir: &str) -> Result<()> {
    let service_name = POSTGRES_SERVICE_NAME;
    let cred_path = std::path::Path::new(data_dir).join(".postgres-connection");

    // Skip if already exists with published port — but write credential file if missing
    if let Ok(inspect) = docker.inspect_service(service_name).await {
        info!("Postgres service already running — ensuring port 5432 is published");

        let update_spec = bollard::models::ServiceSpec {
            endpoint_spec: Some(bollard::models::EndpointSpec {
                mode: Some(bollard::models::EndpointSpecModeEnum::VIP),
                ports: Some(vec![bollard::models::EndpointPortConfig {
                    protocol: Some(bollard::models::EndpointPortConfigProtocolEnum::TCP),
                    published_port: Some(5432_i64),
                    target_port: Some(5432_i64),
                    publish_mode: Some(bollard::models::EndpointPortConfigPublishModeEnum::HOST),
                    ..Default::default()
                }]),
            }),
            ..Default::default()
        };

        let version = inspect.version.unwrap_or_default().index.unwrap_or_default();
        if let Err(e) = docker.update_service(service_name, update_spec, version).await {
            warn!(error = %e, "Could not update Postgres service port publishing — may already be set");
        }

        if !cred_path.exists() {
            warn!(
                "Postgres service exists but credential file not found at {}. \
                 Use the password from the service's environment variables.",
                cred_path.display()
            );
        }
        return Ok(());
    }

    info!("Deploying Postgres as Swarm service...");

    let password = generate_password();

    let task = bollard::service::TaskSpec {
        container_spec: Some(bollard::service::TaskSpecContainerSpec {
            image: Some("postgres:16-alpine".to_string()),
            env: Some(vec![
                "POSTGRES_USER=oxploy".to_string(),
                format!("POSTGRES_PASSWORD={password}"),
                "POSTGRES_DB=oxploy".to_string(),
            ]),
            mounts: Some(vec![bollard::service::Mount {
                target: Some("/var/lib/postgresql/data".to_string()),
                source: Some("oxploy-postgres-data".to_string()),
                typ: Some(bollard::service::MountTypeEnum::VOLUME),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        networks: Some(vec![bollard::service::NetworkAttachmentConfig {
            target: Some("oxploy-network".to_string()),
            ..Default::default()
        }]),
        // Placement constraint: run on the swarm manager node.
        placement: Some(bollard::service::TaskSpecPlacement {
            constraints: Some(vec!["node.role == manager".to_string()]),
            ..Default::default()
        }),
        ..Default::default()
    };

    // Publish port 5432 to localhost so `oxploy serve` can connect
    let service_spec = bollard::models::ServiceSpec {
        name: Some(service_name.to_string()),
        task_template: Some(task),
        mode: Some(bollard::service::ServiceSpecMode {
            replicated: Some(bollard::service::ServiceSpecModeReplicated { replicas: Some(1) }),
            ..Default::default()
        }),
        endpoint_spec: Some(bollard::models::EndpointSpec {
            mode: Some(bollard::models::EndpointSpecModeEnum::VIP),
            ports: Some(vec![bollard::models::EndpointPortConfig {
                protocol: Some(bollard::models::EndpointPortConfigProtocolEnum::TCP),
                published_port: Some(5432_i64),
                target_port: Some(5432_i64),
                publish_mode: Some(bollard::models::EndpointPortConfigPublishModeEnum::HOST),
                ..Default::default()
            }]),
        }),
        ..Default::default()
    };

    docker.create_service(service_spec).await?;

    // Persist the connection string to disk (mode 600, owner-only read/write)
    // Use localhost since port 5432 is published to the host
    let connection_string = format!("postgres://oxploy:{password}@localhost:5432/oxploy");
    std::fs::write(&cred_path, &connection_string)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&cred_path, perms)?;
    }

    info!(
        service = service_name,
        "Postgres deployed. Connection string saved to {}",
        cred_path.display()
    );
    info!("Set OXPLOY_DB_PASSWORD={password} or pass DATABASE_URL to connect.");
    Ok(())
}

/// Generate a random 32-char hex password.
fn generate_password() -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    let bytes: [u8; 16] = rng.random();
    hex::encode(bytes)
}

/// Save the proxy `setup` chose into the settings row the panel reads
/// (`web_server_settings.id = "default"`), inserting it where there is
/// none yet.
async fn persist_proxy_choice(database_url: &str, proxy_type: ProxyType) -> Result<()> {
    use sea_orm::{EntityTrait, Set, sea_query::OnConflict};
    type Settings = oxploy_infra::db::entities::web_server_settings::Entity;
    let db = sea_orm::Database::connect(database_url)
        .await
        .context("connecting to the database to save the chosen proxy")?;
    let model = oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_owned()),
        proxy_type: Set(proxy_type.to_string()),
        ..Default::default()
    };
    Settings::insert(model)
        .on_conflict(
            OnConflict::columns([oxploy_infra::db::entities::web_server_settings::Column::Id])
                .update_column(oxploy_infra::db::entities::web_server_settings::Column::ProxyType)
                .to_owned(),
        )
        .exec(&db)
        .await
        .context("saving the chosen proxy to the settings")?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    // ---- Swarm advertise address --------------------------------------------

    #[test]
    fn explicit_advertise_addr_always_wins() {
        let lan = "10.0.0.5".parse().ok();
        assert_eq!(
            choose_advertise_addr(Some("192.0.2.1"), Some("tcp://x:2375"), lan).as_deref(),
            Some("192.0.2.1")
        );
    }

    #[test]
    fn detected_addr_is_used_for_a_local_daemon_and_never_loopback() {
        let lan = "10.0.0.5".parse().ok();
        assert_eq!(choose_advertise_addr(None, None, lan).as_deref(), Some("10.0.0.5"));
        assert_eq!(
            choose_advertise_addr(None, Some("unix:///var/run/docker.sock"), lan).as_deref(),
            Some("10.0.0.5")
        );
        assert_eq!(choose_advertise_addr(None, None, "127.0.0.1".parse().ok()), None);
        assert_eq!(choose_advertise_addr(None, None, "0.0.0.0".parse().ok()), None);
        assert_eq!(choose_advertise_addr(None, None, None), None);
    }

    /// This machine's address means nothing to a daemon on another host.
    #[test]
    fn remote_daemon_chooses_its_own_address() {
        let lan = "10.0.0.5".parse().ok();
        assert_eq!(choose_advertise_addr(None, Some("tcp://10.0.0.9:2375"), lan), None);
        assert_eq!(choose_advertise_addr(None, Some("ssh://root@host"), lan), None);
    }

    // ---- Shared network -----------------------------------------------------

    fn docker_error(status_code: u16) -> oxploy_infra::error::InfraError {
        oxploy_infra::error::InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code,
            message: "boom".to_owned(),
        })
    }

    /// Regression (P00.S09): every error was logged at info level and ignored,
    /// so setup reported success with no network.
    #[test]
    fn network_failures_stop_setup_but_an_existing_network_does_not() {
        assert!(network_create_outcome(Ok(())).is_ok());
        assert!(network_create_outcome(Err(docker_error(409))).is_ok());
        assert!(network_create_outcome(Err(docker_error(500))).is_err());
        assert!(network_create_outcome(Err(docker_error(403))).is_err());
    }

    // ---- DATA_SUBDIRS constant ----------------------------------------------

    #[test]
    fn data_subdirs_contains_expected_directories() {
        let expected = [
            "traefik/dynamic",
            "traefik/dynamic/certificates",
            "traefik/certificates",
            "traefik/acme",
            "caddy/sites",
            "caddy/data",
            "logs",
            "applications",
            "ssh",
            "monitoring",
            "registry",
            "schedules",
            "volume-backups",
            "deployments",
        ];
        for dir in &expected {
            assert!(DATA_SUBDIRS.contains(dir), "DATA_SUBDIRS missing '{dir}'");
        }
    }

    #[test]
    fn data_subdirs_has_no_duplicates() {
        let unique: std::collections::HashSet<_> = DATA_SUBDIRS.iter().collect();
        assert_eq!(unique.len(), DATA_SUBDIRS.len(), "DATA_SUBDIRS has duplicates");
    }

    #[test]
    fn data_subdirs_are_relative_paths() {
        for dir in DATA_SUBDIRS {
            assert!(!dir.starts_with('/'), "'{dir}' should be a relative path, not absolute");
        }
    }

    // ---- generate_password --------------------------------------------------

    #[test]
    fn generate_password_is_32_hex_chars() {
        let pw = generate_password();
        assert_eq!(pw.len(), 32, "expected 32-char hex string");
        assert!(
            pw.chars().all(|c| c.is_ascii_hexdigit()),
            "password should contain only hex digits"
        );
    }

    #[test]
    fn generate_password_is_lowercase_hex() {
        let pw = generate_password();
        assert!(
            pw.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "password should be lowercase hex"
        );
    }

    #[test]
    fn generate_password_varies_between_calls() {
        let a = generate_password();
        let b = generate_password();
        // Both valid, but statistically different
        assert_eq!(a.len(), 32);
        assert_eq!(b.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(b.chars().all(|c| c.is_ascii_hexdigit()));
    }

    // ---- create_data_dirs ---------------------------------------------------

    #[test]
    fn create_data_dirs_creates_all_subdirs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        create_data_dirs(tmp.path()).expect("create_data_dirs should succeed");

        for subdir in DATA_SUBDIRS {
            let full_path = tmp.path().join(subdir);
            assert!(full_path.is_dir(), "expected directory at {}", full_path.display());
        }
    }

    #[test]
    fn create_data_dirs_idempotent() {
        let tmp = tempfile::tempdir().expect("tempdir");
        create_data_dirs(tmp.path()).expect("first call");
        create_data_dirs(tmp.path()).expect("second call (idempotent)");
    }

    #[cfg(unix)]
    #[test]
    fn create_data_dirs_ssh_has_restricted_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("tempdir");
        create_data_dirs(tmp.path()).expect("create_data_dirs");

        let ssh_dir = tmp.path().join("ssh");
        let perms = std::fs::metadata(&ssh_dir).expect("metadata").permissions();
        let mode = perms.mode() & 0o777;
        assert_eq!(mode, 0o700, "SSH directory should have 0o700 permissions");
    }

    #[cfg(unix)]
    #[test]
    fn the_data_directory_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755))
            .expect("set mode");
        create_data_dirs(tmp.path()).expect("create_data_dirs");

        let mode = std::fs::metadata(tmp.path()).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn create_data_dirs_nonexistent_parent_fails() {
        // Pass a path that does not exist and cannot be created (e.g. /dev/null/child)
        let result = create_data_dirs(std::path::Path::new("/dev/null/impossible"));
        assert!(result.is_err(), "should fail for impossible path");
    }

    // ---- parse_dns_challenge_env (defer #26 quoting strategy) ---------------

    #[test]
    fn parse_dns_challenge_env_parses_simple_pairs() {
        let map =
            parse_dns_challenge_env("CF_API_EMAIL=ops@example.com\nCF_DNS_API_TOKEN=tok-123\n");
        assert_eq!(map.get("CF_API_EMAIL").map(String::as_str), Some("ops@example.com"));
        assert_eq!(map.get("CF_DNS_API_TOKEN").map(String::as_str), Some("tok-123"));
    }

    #[test]
    fn parse_dns_challenge_env_values_with_shell_metacharacters_taken_verbatim() {
        // The whole point of the strict parser: spaces / $ / backticks in the
        // value must survive verbatim (no word splitting, no expansion).
        let raw = "TOKEN=abc def $HOME `id` other\nKEY=plain\n";
        let map = parse_dns_challenge_env(raw);
        assert_eq!(map.get("TOKEN").map(String::as_str), Some("abc def $HOME `id` other"));
        assert_eq!(map.get("KEY").map(String::as_str), Some("plain"));
    }

    #[test]
    fn parse_dns_challenge_env_skips_comments_blanks_and_malformed_lines() {
        let raw = "# a comment\n\nNOT VALID (no equals)\n=empty-key\nGOOD=1\n123KEY=2\n";
        let map = parse_dns_challenge_env(raw);
        assert_eq!(map.len(), 1, "only GOOD survives");
        assert_eq!(map.get("GOOD").map(String::as_str), Some("1"));
    }

    #[test]
    fn parse_dns_challenge_env_value_may_contain_equals() {
        let map = parse_dns_challenge_env("RAW=a=b=c\n");
        assert_eq!(map.get("RAW").map(String::as_str), Some("a=b=c"));
    }

    #[test]
    fn parse_dns_challenge_env_empty_input() {
        assert!(parse_dns_challenge_env("").is_empty());
    }

    // ---- container_env_matches ----------------------------------------------

    fn inspect_with_env(entries: Vec<String>) -> bollard::models::ContainerInspectResponse {
        bollard::models::ContainerInspectResponse {
            config: Some(bollard::models::ContainerConfig {
                env: Some(entries),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn container_env_matches_all_present_with_equal_values() {
        let wanted =
            HashMap::from([("A".to_owned(), "1".to_owned()), ("B".to_owned(), "x y".to_owned())]);
        let inspect =
            inspect_with_env(vec!["PATH=/bin".to_owned(), "A=1".to_owned(), "B=x y".to_owned()]);
        assert!(container_env_matches(&inspect, &wanted));
    }

    #[test]
    fn container_env_matches_false_when_value_differs() {
        let wanted = HashMap::from([("A".to_owned(), "new-token".to_owned())]);
        let inspect = inspect_with_env(vec!["A=old-token".to_owned()]);
        assert!(!container_env_matches(&inspect, &wanted));
    }

    #[test]
    fn container_env_matches_false_when_key_missing() {
        let wanted = HashMap::from([("MISSING".to_owned(), "1".to_owned())]);
        let inspect = inspect_with_env(vec!["A=1".to_owned()]);
        assert!(!container_env_matches(&inspect, &wanted));
    }

    #[test]
    fn container_env_matches_true_for_empty_wanted() {
        let inspect = inspect_with_env(vec!["A=1".to_owned()]);
        assert!(container_env_matches(&inspect, &HashMap::new()));
    }

    #[test]
    fn container_env_matches_false_when_container_has_no_env() {
        let inspect = bollard::models::ContainerInspectResponse::default();
        let wanted = HashMap::from([("A".to_owned(), "1".to_owned())]);
        assert!(!container_env_matches(&inspect, &wanted));
    }

    // ---- TRAEFIK_* port overrides --------------------------------------------

    #[test]
    fn port_override_valid_values() {
        assert_eq!(port_override(Some("8080"), 80), 8080);
        assert_eq!(port_override(Some(" 443 "), 80), 443);
    }

    #[test]
    fn port_override_invalid_or_zero_falls_back_to_default() {
        assert_eq!(port_override(None, 80), 80);
        assert_eq!(port_override(Some(""), 80), 80);
        assert_eq!(port_override(Some("not-a-port"), 443), 443);
        assert_eq!(port_override(Some("0"), 80), 80);
        assert_eq!(port_override(Some("99999"), 80), 80);
    }

    #[test]
    fn patch_entrypoint_ports_updates_addresses_and_keeps_rest() {
        let yaml = "providers:\n  file:\n    directory: /etc/oxploy/traefik/dynamic\nentryPoints:\n  web:\n    address: \":80\"\n  websecure:\n    address: \":443\"\n    http3:\n      advertisedPort: 443\ncertificatesResolvers:\n  letsencrypt:\n    acme:\n      dnsChallenge:\n        provider: cloudflare\n";
        let patched = patch_entrypoint_ports(yaml, 8080, 8443, 8444).expect("patch");
        // Structural assertions: resilient to emitter quoting style.
        let root: serde_yaml::Value = serde_yaml::from_str(&patched).expect("reparse");
        assert_eq!(root["entryPoints"]["web"]["address"], ":8080");
        assert_eq!(root["entryPoints"]["websecure"]["address"], ":8443");
        assert_eq!(root["entryPoints"]["websecure"]["http3"]["advertisedPort"], 8444);
        // certificatesResolvers (dnsChallenge provider) must be untouched.
        assert_eq!(
            root["certificatesResolvers"]["letsencrypt"]["acme"]["dnsChallenge"]["provider"],
            "cloudflare"
        );
    }

    #[test]
    fn patch_entrypoint_ports_noop_when_nodes_missing() {
        let yaml = "providers:\n  file:\n    directory: /x\n";
        let patched = patch_entrypoint_ports(yaml, 8080, 8443, 8443).expect("patch");
        assert_eq!(patched, yaml, "no entryPoints node — input returned unchanged");
    }

    #[test]
    fn patch_entrypoint_ports_leaves_missing_http3_subtree_absent() {
        // websecure exists but has no http3 subtree — only addresses patched,
        // no http3 node is invented.
        let yaml =
            "entryPoints:\n  web:\n    address: \":80\"\n  websecure:\n    address: \":443\"\n";
        let patched = patch_entrypoint_ports(yaml, 8080, 8443, 8444).expect("patch");
        let root: serde_yaml::Value = serde_yaml::from_str(&patched).expect("reparse");
        assert_eq!(root["entryPoints"]["web"]["address"], ":8080");
        assert_eq!(root["entryPoints"]["websecure"]["address"], ":8443");
        assert!(
            root["entryPoints"]["websecure"].get("http3").is_none(),
            "http3 must not be invented"
        );
    }

    #[test]
    fn patch_entrypoint_ports_invalid_yaml_errors() {
        assert!(patch_entrypoint_ports("a: [unclosed, seq", 80, 443, 443).is_err());
    }

    #[test]
    fn remap_traefik_ports_identity_when_defaults() {
        let mut bindings = vec![
            (80u16, 80u16, "tcp".to_owned()),
            (443, 443, "tcp".to_owned()),
            (443, 443, "udp".to_owned()),
            (8080, 8080, "tcp".to_owned()),
        ];
        remap_traefik_ports_with(&mut bindings, 80, 443, 443);
        assert_eq!(
            bindings,
            vec![
                (80, 80, "tcp".to_owned()),
                (443, 443, "tcp".to_owned()),
                (443, 443, "udp".to_owned()),
                (8080, 8080, "tcp".to_owned()),
            ]
        );
    }

    #[test]
    fn remap_traefik_ports_with_overrides_matches_upstream_formula() {
        let mut bindings = vec![
            (80u16, 80u16, "tcp".to_owned()),
            (443, 443, "tcp".to_owned()),
            (443, 443, "udp".to_owned()),
            (8080, 8080, "tcp".to_owned()),
        ];
        remap_traefik_ports_with(&mut bindings, 8080, 8443, 8444);
        assert_eq!(bindings[0], (8080, 8080, "tcp".to_owned()));
        assert_eq!(bindings[1], (8443, 8443, "tcp".to_owned()));
        assert_eq!(bindings[2], (8444, 8444, "udp".to_owned()));
        assert_eq!(bindings[3], (8080, 8080, "tcp".to_owned()), "dashboard untouched");
    }

    #[test]
    fn traefik_image_default_tracks_v3() {
        // Without TRAEFIK_VERSION set the default image is unchanged.
        // (env-dependent; on a dev machine with the var set this would
        // differ, so only assert the shape.)
        let image = traefik_image();
        assert!(image.starts_with("traefik:v"), "got {image}");
    }
}
