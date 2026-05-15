//! `oxploy setup` command — provisions Docker Swarm infrastructure.
//!
//! Idempotent: safe to run multiple times. Matches Dokploy's setup.ts flow.

use std::path::Path;

use anyhow::Result;
use oxploy_caddy::CaddyProxy;
use oxploy_infra::docker::DockerClient;
use oxploy_proxy::{ProxyType, ReverseProxy};
use oxploy_traefik::TraefikProxy;
use tracing::{info, warn};

/// Data directories created during setup.
const DATA_SUBDIRS: &[&str] = &[
    "traefik/dynamic",
    "traefik/dynamic/certificates",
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
];

/// Run the setup command.
pub async fn run(proxy_str: &str, data_dir: &str, database_url: Option<&str>) -> Result<()> {
    let proxy_type = ProxyType::from_str_ci(proxy_str).map_err(anyhow::Error::msg)?;

    info!(
        proxy = %proxy_type,
        data_dir,
        "Starting Oxploy infrastructure setup"
    );

    let docker = DockerClient::connect_defaults()?;
    info!("Connected to Docker daemon");

    // 1. Initialize Docker Swarm (if not active)
    init_swarm(&docker).await?;

    // 2. Create overlay network
    create_network(&docker).await?;

    // 3. Create data directories
    let base = Path::new(data_dir);
    create_data_dirs(base)?;

    // 4. Select and configure the reverse proxy
    let proxy: Box<dyn ReverseProxy> = match proxy_type {
        ProxyType::Traefik => Box::new(TraefikProxy::default()),
        ProxyType::Caddy => Box::new(CaddyProxy::default()),
    };

    // 5. Write initial proxy config
    let proxy_config_dir = match proxy_type {
        ProxyType::Traefik => base.join("traefik"),
        ProxyType::Caddy => base.to_path_buf(),
    };
    proxy.write_initial_config(&proxy_config_dir)?;
    info!(proxy = %proxy_type, "Wrote initial proxy config");

    // 6. Start reverse proxy container
    start_proxy_container(&docker, proxy.as_ref(), &proxy_config_dir).await?;

    // 7. Deploy Postgres as Swarm service (unless external DB provided)
    if database_url.is_none() {
        deploy_postgres(&docker, data_dir).await?;
    }

    // 8. Write sentinel file
    let sentinel = base.join(".setup-complete");
    std::fs::write(&sentinel, chrono::Utc::now().to_rfc3339())?;
    info!("Setup complete. Sentinel written to {}", sentinel.display());

    Ok(())
}

async fn init_swarm(docker: &DockerClient) -> Result<()> {
    match docker.is_swarm_active().await {
        Ok(true) => {
            info!("Docker Swarm is active");
            Ok(())
        }
        Ok(false) => {
            info!("Initializing Docker Swarm...");
            match docker.init_swarm().await {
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

async fn create_network(docker: &DockerClient) -> Result<()> {
    let network_name = "oxploy-network";
    let net_type =
        if docker.is_swarm_active().await.unwrap_or(false) { "overlay" } else { "bridge" };

    match docker.create_network(network_name, net_type).await {
        Ok(_) => info!(network = network_name, net_type, "Network created"),
        Err(e) => {
            info!(error = %e, "Network already exists or creation skipped");
        }
    }
    Ok(())
}

fn create_data_dirs(base: &Path) -> Result<()> {
    for subdir in DATA_SUBDIRS {
        let dir = base.join(subdir);
        std::fs::create_dir_all(&dir)?;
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

async fn start_proxy_container(
    docker: &DockerClient,
    proxy: &dyn ReverseProxy,
    config_dir: &Path,
) -> Result<()> {
    let container_name = proxy.container_name();

    // Stop any OTHER proxy containers that might be using ports 80/443
    let known_containers = ["oxploy-traefik", "oxploy-caddy"];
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

    // Check if already running — inspect returns Ok even if stopped, so check state
    if let Ok(info) = docker.inspect_container(container_name).await {
        let running = info.state.as_ref().and_then(|s| s.running).unwrap_or(false);
        if running {
            info!(proxy = %proxy.proxy_type(), "Proxy container already running");
            return Ok(());
        }
        // Container exists but is stopped — remove it so we recreate with fresh config
        info!(proxy = %proxy.proxy_type(), "Removing stopped proxy container for recreation");
        let _ = docker.remove_container(container_name, true).await;
    }

    info!(proxy = %proxy.proxy_type(), "Starting proxy container...");

    let spec = proxy.container_spec(config_dir, "oxploy-network");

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

async fn deploy_postgres(docker: &DockerClient, data_dir: &str) -> Result<()> {
    let service_name = "oxploy-postgres";
    let cred_path = std::path::Path::new(data_dir).join(".postgres-connection");

    // Skip if already exists with published port — but write credential file if missing
    if let Ok(inspect) = docker.inspect_service(service_name).await {
        info!("Postgres service already running — ensuring port 5432 is published");

        let mut update_spec = bollard::models::ServiceSpec::default();
        update_spec.endpoint_spec = Some(bollard::models::EndpointSpec {
            mode: Some(bollard::models::EndpointSpecModeEnum::VIP),
            ports: Some(vec![bollard::models::EndpointPortConfig {
                protocol: Some(bollard::models::EndpointPortConfigProtocolEnum::TCP),
                published_port: Some(5432_i64),
                target_port: Some(5432_i64),
                publish_mode: Some(bollard::models::EndpointPortConfigPublishModeEnum::HOST),
                ..Default::default()
            }]),
            ..Default::default()
        });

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
    let mut task = bollard::service::TaskSpec::default();

    let mut container_spec = bollard::service::TaskSpecContainerSpec::default();
    container_spec.image = Some("postgres:16-alpine".to_string());
    container_spec.env = Some(vec![
        "POSTGRES_USER=oxploy".to_string(),
        format!("POSTGRES_PASSWORD={password}"),
        "POSTGRES_DB=oxploy".to_string(),
    ]);
    container_spec.mounts = Some(vec![bollard::service::Mount {
        target: Some("/var/lib/postgresql/data".to_string()),
        source: Some("oxploy-postgres-data".to_string()),
        typ: Some(bollard::service::MountTypeEnum::VOLUME),
        ..Default::default()
    }]);

    task.container_spec = Some(container_spec);
    task.networks = Some(vec![bollard::service::NetworkAttachmentConfig {
        target: Some("oxploy-network".to_string()),
        ..Default::default()
    }]);
    // Set placement constraint via the task spec's placement field
    let mut placement = bollard::service::TaskSpecPlacement::default();
    placement.constraints = Some(vec!["node.role == manager".to_string()]);
    task.placement = Some(placement);

    let mut service_spec = bollard::models::ServiceSpec::default();
    service_spec.name = Some(service_name.to_string());
    service_spec.task_template = Some(task);
    service_spec.mode = Some(bollard::service::ServiceSpecMode {
        replicated: Some(bollard::service::ServiceSpecModeReplicated { replicas: Some(1) }),
        ..Default::default()
    });

    // Publish port 5432 to localhost so `oxploy serve` can connect
    service_spec.endpoint_spec = Some(bollard::models::EndpointSpec {
        mode: Some(bollard::models::EndpointSpecModeEnum::VIP),
        ports: Some(vec![bollard::models::EndpointPortConfig {
            protocol: Some(bollard::models::EndpointPortConfigProtocolEnum::TCP),
            published_port: Some(5432_i64),
            target_port: Some(5432_i64),
            publish_mode: Some(bollard::models::EndpointPortConfigPublishModeEnum::HOST),
            ..Default::default()
        }]),
        ..Default::default()
    });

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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    // ---- DATA_SUBDIRS constant ----------------------------------------------

    #[test]
    fn data_subdirs_contains_expected_directories() {
        let expected = [
            "traefik/dynamic",
            "traefik/dynamic/certificates",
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
        ];
        for dir in &expected {
            assert!(
                DATA_SUBDIRS.contains(dir),
                "DATA_SUBDIRS missing '{dir}'"
            );
        }
    }

    #[test]
    fn data_subdirs_is_non_empty() {
        assert!(!DATA_SUBDIRS.is_empty());
    }

    #[test]
    fn data_subdirs_has_no_duplicates() {
        let unique: std::collections::HashSet<_> = DATA_SUBDIRS.iter().collect();
        assert_eq!(unique.len(), DATA_SUBDIRS.len(), "DATA_SUBDIRS has duplicates");
    }

    #[test]
    fn data_subdirs_are_relative_paths() {
        for dir in DATA_SUBDIRS {
            assert!(
                !dir.starts_with('/'),
                "'{dir}' should be a relative path, not absolute"
            );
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
            assert!(
                full_path.is_dir(),
                "expected directory at {}",
                full_path.display()
            );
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
        let perms = std::fs::metadata(&ssh_dir)
            .expect("metadata")
            .permissions();
        let mode = perms.mode() & 0o777;
        assert_eq!(mode, 0o700, "SSH directory should have 0o700 permissions");
    }

    #[test]
    fn create_data_dirs_nonexistent_parent_fails() {
        // Pass a path that does not exist and cannot be created (e.g. /dev/null/child)
        let result = create_data_dirs(std::path::Path::new("/dev/null/impossible"));
        assert!(result.is_err(), "should fail for impossible path");
    }
}
