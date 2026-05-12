//! Server startup logic.

use anyhow::Result;
use clap::Args;
use oxploy_api::state::{AppConfig, AppState};
use sea_orm::Database;

/// Server configuration.
#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Bind address.
    #[arg(long, default_value = "0.0.0.0:3000")]
    pub bind: String,
    /// Database URL.
    #[arg(long, env = "DATABASE_URL", default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy")]
    pub database_url: String,
    /// Session secret.
    #[arg(long, env = "OXPLOY_SECRET", default_value = "change-me-in-production")]
    pub secret: String,
    /// Data directory.
    #[arg(long, default_value = "/var/lib/oxploy")]
    pub data_dir: String,
    /// Admin SPA directory.
    #[arg(long, default_value = "/usr/local/share/oxploy/admin")]
    pub admin_dir: String,
}

/// Start the HTTP server with graceful shutdown.
pub async fn run(args: ServeArgs) -> Result<()> {
    let config = AppConfig {
        bind_addr: args.bind.clone(),
        secret: args.secret.clone(),
        data_dir: args.data_dir.clone(),
        admin_dir: std::path::PathBuf::from(&args.admin_dir),
    };

    tracing::info!(
        database_url = %mask_db_url(&args.database_url),
        "Connecting to database"
    );
    let db = Database::connect(&args.database_url).await?;
    tracing::info!("Database connected");

    let docker = oxploy_infra::docker::DockerClient::connect_defaults()?;
    tracing::info!("Docker connected");

    // Initialize Docker infrastructure (non-blocking)
    let docker_clone = docker.clone();
    tokio::spawn(async move {
        initialize_docker_infra(&docker_clone).await;
    });

    let state = AppState::new(db, config, docker);
    let app = oxploy_api::app(state).into_make_service();

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(bind = %args.bind, "Oxploy server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("Server shut down gracefully");
    Ok(())
}

/// Wait for Ctrl+C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("received Ctrl+C"),
        () = terminate => tracing::info!("received SIGTERM"),
    }
}

/// Mask password in database URL for logging.
fn mask_db_url(url: &str) -> String {
    if let Some(at_pos) = url.find("://") {
        let rest = &url[at_pos + 3..];
        if let Some(at_sign) = rest.find('@') {
            let credentials = &rest[..at_sign];
            if let Some(colon) = credentials.find(':') {
                let prefix = &url[..at_pos + 3 + colon + 1];
                let suffix = &url[at_pos + 3 + at_sign..];
                return format!("{prefix}****{suffix}");
            }
        }
    }
    url.to_string()
}

/// Initialize Docker Swarm, oxploy network, and ensure Traefik is running.
async fn initialize_docker_infra(docker: &oxploy_infra::docker::DockerClient) {
    // Initialize Swarm if not already active
    match docker.is_swarm_active().await {
        Ok(true) => tracing::info!("Docker Swarm is active"),
        Ok(false) => {
            tracing::info!("Initializing Docker Swarm...");
            match docker.init_swarm().await {
                Ok(node_id) => tracing::info!(node_id = %node_id, "Swarm initialized"),
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to init Swarm (may already be active)");
                }
            }
        }
        Err(e) => tracing::warn!(error = %e, "Could not check Swarm status"),
    }

    // Create the oxploy overlay network if it doesn't exist
    let network_name = "oxploy-network";
    match docker.create_network(network_name, "overlay").await {
        Ok(_) => tracing::info!(network = network_name, "Network created"),
        Err(e) => {
            tracing::debug!(error = %e, "Network creation skipped (may already exist)");
        }
    }

    // Create Traefik config directories
    let traefik_dir = std::path::Path::new("/etc/oxploy/traefik");
    if let Err(e) = std::fs::create_dir_all(traefik_dir.join("dynamic")) {
        tracing::debug!(error = %e, "Traefik dir creation skipped");
    }

    // Start Traefik if not already running
    let traefik_service = "oxploy-traefik";
    match docker.inspect_service(traefik_service).await {
        Ok(_) => tracing::info!("Traefik service already running"),
        Err(_) => {
            tracing::info!("Starting Traefik via docker service create...");
            let output = tokio::process::Command::new("docker")
                .args([
                    "service", "create",
                    "--name", traefik_service,
                    "--network", "oxploy-network",
                    "-p", "80:80",
                    "-p", "443:443",
                    "-p", "8080:8080",
                    "--mount", "type=bind,source=/var/run/docker.sock,target=/var/run/docker.sock,readonly",
                    "--mount", "type=bind,source=/etc/oxploy/traefik,target=/etc/oxploy/traefik",
                    "traefik:v3",
                    "--providers.docker=true",
                    "--providers.docker.exposedbydefault=false",
                    "--providers.docker.network=oxploy-network",
                    "--providers.file.directory=/etc/oxploy/traefik/dynamic",
                    "--providers.file.watch=true",
                    "--entrypoints.web.address=:80",
                    "--entrypoints.websecure.address=:443",
                    "--api.insecure=true",
                ])
                .output()
                .await;

            match output {
                Ok(o) if o.status.success() => tracing::info!("Traefik service created"),
                Ok(o) => {
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    tracing::warn!(%stderr, "Traefik service creation output");
                }
                Err(e) => tracing::warn!(error = %e, "Failed to run docker service create"),
            }
        }
    }
}
