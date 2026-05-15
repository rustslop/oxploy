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
    #[arg(long)]
    pub admin_dir: Option<String>,
    /// Public URL of the admin UI (for password-reset links, CORS, etc.).
    #[arg(long, env = "OXPLOY_ADMIN_URL", default_value = "http://localhost:3000")]
    pub admin_url: String,
    /// Skip infrastructure verification (for docker-compose dev).
    #[arg(long)]
    pub no_setup: bool,
}

/// Start the HTTP server with graceful shutdown.
pub async fn run(args: ServeArgs) -> Result<()> {
    let admin_dir = resolve_admin_dir(args.admin_dir.as_deref());
    tracing::info!(admin_dir = %admin_dir.display(), "Admin SPA directory");

    let config = AppConfig {
        bind_addr: args.bind.clone(),
        secret: args.secret.clone(),
        data_dir: args.data_dir.clone(),
        admin_dir,
        admin_url: args.admin_url.clone(),
    };

    tracing::info!(
        database_url = %mask_db_url(&args.database_url),
        "Connecting to database"
    );
    let db = Database::connect(&args.database_url).await?;
    tracing::info!("Database connected");

    // Cancel any deployments stuck in "Running" from a previous crash.
    // This must happen before the scheduler or HTTP server starts, to
    // ensure advisory locks are not held by ghost deployments.
    match oxploy_infra::db::services::core::cancel_stale_running_deployments(&db).await {
        Ok(0) => tracing::info!("no stale deployments to cancel"),
        Ok(n) => tracing::info!(n, "cancelled stale running deployments from previous session"),
        Err(e) => tracing::warn!(error = %e, "failed to cancel stale deployments — continuing"),
    }

    let docker = oxploy_infra::docker::DockerClient::connect_defaults()?;
    tracing::info!("Docker connected");

    // Verify infrastructure is provisioned (lightweight check, no creation)
    if !args.no_setup {
        verify_infrastructure(&docker).await;
    }

    let mut state = AppState::new(db, config.clone(), docker.clone());

    // Start the cron scheduler (loads enabled schedules from DB)
    let scheduler = oxploy_jobs::scheduler::JobScheduler::new(
        sea_orm::Database::connect(&args.database_url).await?,
        docker,
    )
    .await
    .map_err(|e| anyhow::anyhow!("failed to create scheduler: {e}"))?;

    let schedule_count = scheduler.load_from_db().await.unwrap_or(0);
    tracing::info!(schedule_count, "scheduler loaded");

    scheduler
        .start()
        .await
        .map_err(|e| anyhow::anyhow!("failed to start scheduler: {e}"))?;

    // Register nightly Docker cleanup crons from server settings
    match scheduler.register_cleanup_crons().await {
        Ok(0) => tracing::info!("no Docker cleanup crons registered"),
        Ok(n) => tracing::info!(n, "Docker cleanup crons registered"),
        Err(e) => tracing::warn!(error = %e, "failed to register cleanup crons — continuing"),
    }

    // Share the scheduler with the API layer for live schedule management
    let scheduler_arc = std::sync::Arc::new(scheduler);
    state.scheduler = Some(scheduler_arc.clone());

    let app = oxploy_api::app(state)
        .into_make_service_with_connect_info::<std::net::SocketAddr>();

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

/// Resolve the admin SPA directory.
///
/// Search order:
/// 1. Explicit `--admin-dir` flag
/// 2. `<exe_dir>/../admin/dist` (dev: cargo run from core/)
/// 3. `<exe_dir>/admin` (installed layout)
/// 4. `/usr/local/share/oxploy/admin` (system default)
fn resolve_admin_dir(explicit: Option<&str>) -> std::path::PathBuf {
    if let Some(dir) = explicit {
        return std::path::PathBuf::from(dir);
    }

    let exe = std::env::current_exe().unwrap_or_default();
    let exe_dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));

    // Dev mode: running from core/target/debug/oxploy-cli → ../../admin/dist
    let dev_path = exe_dir.join("..").join("..").join("admin").join("dist");
    if dev_path.join("index.html").exists() {
        return dev_path;
    }

    // Installed: binary in /usr/local/bin/ → ./admin/
    let installed_path = exe_dir.join("admin");
    if installed_path.join("index.html").exists() {
        return installed_path;
    }

    // System default
    let system_path = std::path::PathBuf::from("/usr/local/share/oxploy/admin");
    if system_path.is_dir() {
        return system_path;
    }

    // Fallback: return the dev path even if it doesn't exist yet
    // (the API layer will show a helpful message)
    dev_path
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

/// Lightweight infrastructure verification — checks but does NOT create.
///
/// Logs warnings if anything is missing, suggesting the user run `oxploy setup`.
async fn verify_infrastructure(docker: &oxploy_infra::docker::DockerClient) {
    match docker.is_swarm_active().await {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!("Docker Swarm is not active. Run 'oxploy setup' to provision infrastructure.");
        }
        Err(e) => {
            tracing::warn!(error = %e, "Cannot check Swarm status — continuing without verification");
        }
    }
}
