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
    #[arg(
        long,
        env = "DATABASE_URL",
        default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
    )]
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
        docker.clone(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("failed to create scheduler: {e}"))?;

    let schedule_count = scheduler.load_from_db().await.unwrap_or(0);
    tracing::info!(schedule_count, "scheduler loaded");

    scheduler.start().await.map_err(|e| anyhow::anyhow!("failed to start scheduler: {e}"))?;

    // Register nightly Docker cleanup crons from server settings
    match scheduler.register_cleanup_crons().await {
        Ok(0) => tracing::info!("no Docker cleanup crons registered"),
        Ok(n) => tracing::info!(n, "Docker cleanup crons registered"),
        Err(e) => tracing::warn!(error = %e, "failed to register cleanup crons — continuing"),
    }

    // Share the scheduler with the API layer for live schedule management
    let scheduler_arc = std::sync::Arc::new(scheduler);
    state.scheduler = Some(scheduler_arc.clone());

    // Start apalis job queue workers
    let worker_handle = oxploy_jobs::queue::setup_workers(
        sea_orm::Database::connect(&args.database_url).await?,
        docker,
    )
    .await
    .map_err(|e| anyhow::anyhow!("failed to setup job queue workers: {e}"))?;

    let queue = worker_handle.queue.clone();
    tracing::info!("apalis job queue workers configured");

    // Share the job queue with the API layer for pushing jobs
    state.job_queue = Some(std::sync::Arc::new(queue));

    // Spawn the worker monitor in the background
    tokio::spawn(async move {
        if let Err(e) = worker_handle.monitor.run().await {
            tracing::error!(error = %e, "apalis worker monitor exited with error");
        }
    });
    tracing::info!("apalis worker monitor spawned");

    // Start the monitoring collection loop and container watcher.
    let monitoring_data_dir = std::path::PathBuf::from(&args.data_dir).join("monitoring");
    let collector_config = oxploy_monitoring::collector::CollectorConfig {
        data_dir: monitoring_data_dir,
        interval_secs: 300,
        max_points: 288,
        alert_thresholds: oxploy_monitoring::alert::AlertThreshold::default(),
        server_name: "local".to_string(),
    };
    let docker_raw = state.docker.raw().clone();
    let _monitoring_handle = oxploy_monitoring::collector::start_collection_loop(
        docker_raw.clone(),
        collector_config,
        None,
    );
    tracing::info!("monitoring collection loop started");

    let container_watcher = oxploy_monitoring::container_watcher::ContainerWatcher::new();
    container_watcher.start(&docker_raw);
    tracing::info!("container watcher started");

    let app = oxploy_api::app(state).into_make_service_with_connect_info::<std::net::SocketAddr>();

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(bind = %args.bind, "Oxploy server listening");

    axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;

    tracing::info!("Server shut down gracefully");
    Ok(())
}

/// Wait for Ctrl+C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.expect("failed to install Ctrl+C handler");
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
            tracing::warn!(
                "Docker Swarm is not active. Run 'oxploy setup' to provision infrastructure."
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "Cannot check Swarm status — continuing without verification");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    // ---- mask_db_url --------------------------------------------------------

    #[test]
    fn mask_db_url_standard_postgres() {
        let url = "postgres://oxploy:secret@localhost:5432/oxploy";
        let masked = mask_db_url(url);
        assert_eq!(masked, "postgres://oxploy:****@localhost:5432/oxploy");
    }

    #[test]
    fn mask_db_url_no_password() {
        let url = "postgres://oxploy@localhost:5432/oxploy";
        assert_eq!(mask_db_url(url), url);
    }

    #[test]
    fn mask_db_url_no_at_sign() {
        let url = "postgres://localhost:5432/oxploy";
        assert_eq!(mask_db_url(url), url);
    }

    #[test]
    fn mask_db_url_empty() {
        assert_eq!(mask_db_url(""), "");
    }

    #[test]
    fn mask_db_url_no_scheme() {
        let url = "localhost:5432/oxploy";
        assert_eq!(mask_db_url(url), url);
    }

    #[test]
    fn mask_db_url_with_query_params() {
        let url = "postgres://user:pass@host:5432/db?sslmode=require";
        let masked = mask_db_url(url);
        assert_eq!(masked, "postgres://user:****@host:5432/db?sslmode=require");
    }

    // ---- resolve_admin_dir --------------------------------------------------

    #[test]
    fn resolve_admin_dir_explicit_path() {
        let result = resolve_admin_dir(Some("/custom/admin/path"));
        assert_eq!(result, std::path::PathBuf::from("/custom/admin/path"));
    }

    #[test]
    fn resolve_admin_dir_none_falls_back() {
        // When no explicit path and no index.html exists at any search location,
        // the function should fall back to the dev path derived from the current exe.
        let result = resolve_admin_dir(None);
        // The result should be a valid PathBuf (not empty). We can't predict
        // the exact path because it depends on the test runner's exe location,
        // but we can verify it ends with admin/dist.
        assert!(result.to_string_lossy().contains("admin"));
        assert!(result.to_string_lossy().contains("dist"));
    }

    // ---- ServeArgs clap parsing via Cli wrapper ----------------------------

    /// Helper: parse `oxploy serve <args..>` and return the `ServeArgs`.
    fn parse_serve(args: &[&str]) -> Result<ServeArgs, clap::Error> {
        use clap::Parser;
        let mut full = vec!["oxploy", "serve"];
        full.extend_from_slice(args);
        match crate::Cli::try_parse_from(full)? {
            crate::Cli { command: crate::Commands::Serve(a) } => Ok(a),
            _ => unreachable!("parsed serve but got a different command"),
        }
    }

    #[test]
    fn serve_args_defaults_via_cli() {
        let args = parse_serve(&[]).expect("should parse with defaults");
        assert_eq!(args.bind, "0.0.0.0:3000");
        assert_eq!(args.database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
        assert_eq!(args.secret, "change-me-in-production");
        assert_eq!(args.data_dir, "/var/lib/oxploy");
        assert_eq!(args.admin_url, "http://localhost:3000");
        assert!(args.admin_dir.is_none());
        assert!(!args.no_setup);
    }

    #[test]
    fn serve_args_all_flags_via_cli() {
        let args = parse_serve(&[
            "--bind",
            "1.2.3.4:9000",
            "--database-url",
            "postgres://a:b@c:5432/d",
            "--secret",
            "my-secret",
            "--data-dir",
            "/data",
            "--admin-dir",
            "/admin",
            "--admin-url",
            "https://oxploy.example.com",
            "--no-setup",
        ])
        .expect("should parse");
        assert_eq!(args.bind, "1.2.3.4:9000");
        assert_eq!(args.database_url, "postgres://a:b@c:5432/d");
        assert_eq!(args.secret, "my-secret");
        assert_eq!(args.data_dir, "/data");
        assert_eq!(args.admin_dir.as_deref(), Some("/admin"));
        assert_eq!(args.admin_url, "https://oxploy.example.com");
        assert!(args.no_setup);
    }

    #[test]
    fn serve_args_unknown_flag_fails_via_cli() {
        let result = parse_serve(&["--bogus"]);
        assert!(result.is_err());
    }
}
