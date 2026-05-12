//! Server startup logic.

use anyhow::Result;
use clap::Args;
use std::collections::HashMap;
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
    let data_dir = args.data_dir.clone();
    tokio::spawn(async move {
        initialize_docker_infra(&docker_clone, &data_dir).await;
    });

    let state = AppState::new(db, config.clone(), docker);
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
async fn initialize_docker_infra(docker: &oxploy_infra::docker::DockerClient, data_dir: &str) {
    // Initialize Swarm if not already active
    match docker.is_swarm_active().await {
        Ok(true) => tracing::info!("Docker Swarm is active"),
        Ok(false) => {
            tracing::info!("Initializing Docker Swarm...");
            match docker.init_swarm().await {
                Ok(node_id) => tracing::info!(node_id = %node_id, "Swarm initialized"),
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to init Swarm — deploying without Swarm support");
                }
            }
        }
        Err(e) => tracing::warn!(error = %e, "Could not check Swarm status — continuing without Swarm"),
    }

    // Create the oxploy network (overlay for Swarm, bridge for standalone)
    let network_name = "oxploy-network";
    let net_type = if docker.is_swarm_active().await.unwrap_or(false) {
        "overlay"
    } else {
        "bridge"
    };
    match docker.create_network(network_name, net_type).await {
        Ok(_) => tracing::info!(network = network_name, net_type, "Network created"),
        Err(e) => tracing::debug!(error = %e, "Network creation skipped (may already exist)"),
    }

    // Create Traefik config in the data directory (mounted as a Docker volume)
    let traefik_dir = std::path::Path::new(data_dir).join("traefik");

    // Try to start Traefik as a container (not a Swarm service) since
    // the docker CLI may not be available inside our own container.
    let traefik_container = "oxploy-traefik";
    if docker.inspect_container(traefik_container).await.is_ok() {
        tracing::info!("Traefik container already running");
    } else {
        tracing::info!("Starting Traefik container...");

        // Write static Traefik config if not present
        if let Err(e) = oxploy_traefik::setup::setup_traefik(&traefik_dir).await {
            tracing::warn!(error = %e, "Failed to write Traefik static config");
        }

        let mut labels = HashMap::new();
        labels.insert("com.oxploy.managed".to_owned(), "true".to_owned());

        let env = HashMap::new();

        let traefik_dir_str = traefik_dir.to_string_lossy().to_string();
        // Mount the oxploy-data named volume at /var/lib/oxploy so Traefik
        // can read the config files written by the oxploy container.
        let binds = vec![
            "oxploy_oxploy-data:/var/lib/oxploy:rw".to_owned(),
            "/var/run/docker.sock:/var/run/docker.sock:ro".to_owned(),
        ];
        // Publish HTTP (80) and HTTPS (443), plus Traefik dashboard (8080)
        let port_bindings: Vec<(u16, u16, &str)> = vec![
            (80, 80, "tcp"),
            (443, 443, "tcp"),
            (8080, 8080, "tcp"),
        ];
        let cmd = vec![
            "--configFile".to_owned(),
            format!("{traefik_dir_str}/traefik.yml"),
        ];

        match docker.create_and_start_full(
            traefik_container,
            "traefik:v3",
            env,
            labels,
            binds,
            port_bindings,
            None,
            Some("always"),
            cmd,
        ).await {
            Ok(id) => tracing::info!(id = %id, "Traefik container started on :80/:443"),
            Err(e) => tracing::warn!(error = %e, "Failed to start Traefik — routing will not work until Traefik is started manually"),
        }
    }
}
