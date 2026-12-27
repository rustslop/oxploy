//! Server startup logic.

use anyhow::Result;
use clap::Args;
use oxploy_api::state::{AppConfig, AppState};
use sea_orm::Database;

/// Server configuration.
#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Bind address.
    #[arg(long, env = "OXPLOY_HOST", default_value = "0.0.0.0:3000")]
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
    #[arg(long, env = "OXPLOY_DATA_DIR", default_value = "/var/lib/oxploy")]
    pub data_dir: String,
    /// Admin SPA directory.
    #[arg(long, env = "OXPLOY_ADMIN_DIR")]
    pub admin_dir: Option<String>,
    /// Public URL of the admin UI (for password-reset links, CORS, etc.).
    #[arg(long, env = "OXPLOY_ADMIN_URL", default_value = "http://localhost:3000")]
    pub admin_url: String,
    /// Base URL of the remote template registry (meta.json + blueprints
    /// layout). The default host is not deployed yet, so point this at any
    /// layout-compatible registry to get a remote catalog (TPL-012).
    #[arg(
        long,
        env = "OXPLOY_TEMPLATES_REGISTRY",
        default_value = oxploy_templates::registry::DEFAULT_REGISTRY_URL
    )]
    pub templates_registry: String,
    /// Skip infrastructure verification (for docker-compose dev).
    #[arg(long)]
    pub no_setup: bool,
    /// Explicit opt-in to boot with the default session secret (J-2).
    ///
    /// Only takes effect when `OXPLOY_SECRET` is unset AND the bind address
    /// is non-loopback (the refusal case). Loopback dev boots merely warn.
    #[arg(long, env = "OXPLOY_ALLOW_DEFAULT_SECRET")]
    pub allow_default_secret: bool,
}

/// The known clap default for `OXPLOY_SECRET` (J-2).
const DEFAULT_SECRET: &str = "change-me-in-production";

/// Guard against booting with the publicly-known default session secret
/// (J-2): session cookies signed with this constant are forgeable by anyone.
///
/// Policy:
/// - non-loopback bind (production-like) without an explicit opt-in → refuse;
/// - loopback bind or `--allow-default-secret` → loud warning, continue.
///
/// Returns the warning text when booting may continue with the default.
pub fn default_secret_violation(args: &ServeArgs) -> Result<Option<&'static str>, String> {
    if args.secret != DEFAULT_SECRET {
        return Ok(None);
    }
    if args.allow_default_secret {
        return Ok(Some(
            "OXPLOY_SECRET is the known default but boot was explicitly allowed \
             (--allow-default-secret) — session cookies are forgeable; set a real secret",
        ));
    }
    if is_loopback_bind(&args.bind) {
        return Ok(Some(
            "OXPLOY_SECRET is the known default (dev loopback bind) — session cookies \
             are forgeable; set OXPLOY_SECRET before exposing this server",
        ));
    }
    Err(format!(
        "refusing to boot: OXPLOY_SECRET is the known default \"{DEFAULT_SECRET}\" and the \
         bind address {} is non-loopback; set OXPLOY_SECRET, or pass \
         --allow-default-secret to accept forgeable sessions",
        args.bind
    ))
}

/// Whether a bind address listens on loopback only.
fn is_loopback_bind(bind: &str) -> bool {
    let host = bind.rsplit_once(':').map_or(bind, |(host, _)| host);
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// Start the HTTP server with graceful shutdown.
// Complexity is inherent: startup sequence wires every subsystem in order.
pub async fn run(args: ServeArgs) -> Result<()> {
    // Both rustls crypto providers end up feature-unified into this binary
    // (aws-lc-rs through the SQLx runtime, ring through the mail/WebSocket
    // stacks), and rustls then refuses to pick one itself: the first HTTPS
    // client any handler builds panics the worker thread. Name aws-lc-rs
    // the process default before anything can build a client.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Oxploy starting");

    // J-2: refuse (or loudly warn about) the known default session secret
    // before anything binds or connects.
    match default_secret_violation(&args) {
        Ok(Some(warning)) => tracing::warn!("{warning}"),
        Ok(None) => {}
        Err(reason) => return Err(anyhow::anyhow!(reason)),
    }

    // Boot self-heal (plan task 3): create the data directory layout and the
    // default Traefik static/dynamic config when missing, so a bare
    // `oxploy serve` on an empty host reaches the ready state instead of
    // only warning. Files that already exist are never touched, so a
    // `certificatesResolvers` block saved by the dns-provider flow survives
    // every boot. Failures are warn-only: a read-only data dir must not
    // prevent the API from serving.
    if let Err(e) = crate::setup::create_data_dirs(std::path::Path::new(&args.data_dir)) {
        tracing::warn!(error = %e, data_dir = %args.data_dir, "boot self-heal could not create data directories");
    }
    self_heal_traefik_config(&args.data_dir).await;

    let admin_dir = resolve_admin_dir(args.admin_dir.as_deref());
    tracing::info!(admin_dir = %admin_dir.display(), "Admin SPA directory");

    let config = AppConfig {
        bind_addr: args.bind.clone(),
        secret: args.secret.clone(),
        data_dir: args.data_dir.clone(),
        admin_dir,
        admin_url: args.admin_url.clone(),
        templates_registry_url: args.templates_registry.clone(),
    };

    tracing::info!(
        database_url = %mask_db_url(&args.database_url),
        "Connecting to database"
    );
    let db = Database::connect(&args.database_url).await?;
    oxploy_infra::instance_backup::set_panel_database_url(&args.database_url);
    tracing::info!("Database connected");

    // A fresh panel makes its setup token here and shows it once: only its
    // holder can create the first administrator (IAM-037). A token already
    // made is not shown again, and a panel with an administrator needs none.
    match oxploy_infra::setup::issue_setup_token(&db).await {
        Ok(Some(token)) => crate::setup_token::show(&token),
        Ok(None) => {}
        Err(e) => tracing::warn!(
            error = %e,
            "the setup token could not be made: `oxploy setup-token` prints one"
        ),
    }

    // Re-apply the persisted Traefik dashboard preference (defer
    // R-dashboard-startup): `toggle-apply` is the only path that writes the
    // `api.dashboard` flag into the static config, so a preference saved
    // before a config regeneration would otherwise be lost on every boot.
    // Best-effort — a missing settings row or static config is normal on a
    // fresh host.
    match oxploy_infra::db::services::core::find_web_server_settings(&db, "default").await {
        Ok(Some(settings)) => {
            let static_config =
                oxploy_api::routers::proxy_sync::traefik_static_config(&args.data_dir);
            if let Err(e) = oxploy_api::routers::settings::set_dashboard_flag(
                &static_config,
                settings.traefik_dashboard,
            ) {
                tracing::warn!(error = ?e, "could not re-apply persisted dashboard flag at boot");
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "could not load web server settings at boot"),
    }

    // Crash recovery (P02.S06): the jobs the last run of this server left
    // held go back on the queue or fail, and the deployments nothing can
    // resume are cancelled. What the volume backups that no worker runs
    // stopped is started again (P08.S08). This must happen before the worker
    // pool or the HTTP server starts, so that a job put back is claimed at
    // once and no deployment is being created while the ones without a job
    // are found.
    match oxploy_jobs::recovery::at_boot(&db).await {
        Ok(found) => {
            tracing::info!(
                requeued = found.jobs.requeued.len(),
                failed = found.jobs.failed.len(),
                cancelled_deployments = found.never_resumed,
                terminated_cloud_instances = found.cloud_instances_terminated,
                volumes_let_go = found.volumes_let_go,
                "recovered what the previous run of the server left"
            );
            if !found.jobs.failed.is_empty() {
                // Best-effort, as every notification: `notify_event` logs and
                // swallows the errors of a channel.
                let notify_db = db.clone();
                tokio::spawn(async move {
                    oxploy_jobs::recovery::notify_failed(&notify_db, &found.jobs.failed).await;
                });
            }
        }
        Err(e) => tracing::warn!(
            error = %e,
            "could not recover the jobs the previous run of the server left — continuing"
        ),
    }

    let docker = oxploy_infra::docker::DockerClient::connect_defaults()?;
    tracing::info!("Docker connected");

    // Join the shared network under the name the proxy reaches the panel
    // by (DOM-015), best-effort: without it the proxy's forward-auth,
    // edge and TLS-ask hooks cannot resolve the panel. A panel that is
    // not running in a container has nothing to join and continues.
    if let Err(e) = oxploy_jobs::proxy_routes::attach_panel_container(&docker).await {
        tracing::warn!(
            error = %e,
            "the panel's container could not be joined to the shared network"
        );
    }

    // Verify infrastructure is provisioned (lightweight check, no creation)
    if !args.no_setup {
        verify_infrastructure(&docker).await;
    }

    // Every route of every server is written again from the database as the
    // daemon starts (PRX-020), a minute from now so that each proxy container
    // is up to read its files. The jobs are on the queue, so the task history
    // holds what each did.
    {
        let boot_db = db.clone();
        let data_dir = args.data_dir.clone();
        tokio::spawn(async move {
            match oxploy_jobs::proxy_reconcile::enqueue_for_all_servers(
                &boot_db,
                &data_dir,
                oxploy_jobs::proxy_reconcile::STARTUP_DELAY,
            )
            .await
            {
                Ok(0) => tracing::info!("no route reconcile was queued at startup"),
                Ok(n) => tracing::info!(
                    servers = n,
                    "route reconcile queued at startup for every server"
                ),
                Err(e) => tracing::warn!(
                    error = %e,
                    "the route reconcile could not be queued at startup for every server"
                ),
            }
        });
    }

    let mut state = AppState::new(db.clone(), config.clone());

    // Start the durable job queue worker pool (P02.S03), with the sweeper of
    // the jobs of dead workers (P02.S06) and of the dumps the ended imports
    // left under the data directory (P07.S09). A move of an application or a
    // compose has the job switch its row and then see to the records of its
    // domains, which need the DNS providers and not the database alone
    // (DNS-014).
    let workers = oxploy_jobs::worker::WorkerPool::spawn(
        &db,
        docker.clone(),
        oxploy_jobs::worker::DEFAULT_WORKER_COUNT,
        &args.data_dir,
        oxploy_api::routers::managed_dns::move_followup(state.clone()),
    );

    // Start the cron scheduler (loads enabled schedules from DB)
    let scheduler = oxploy_jobs::scheduler::JobScheduler::new(
        sea_orm::Database::connect(&args.database_url).await?,
        docker,
        &args.data_dir,
    )
    .await
    .map_err(|e| anyhow::anyhow!("failed to create scheduler: {e}"))?;

    // The monitoring sampler keeps the containers of the local server in the
    // history the API answers from (OBS-009): one store for both.
    scheduler.share_history(state.container_history.clone());

    let schedule_count = scheduler.load_from_db().await.unwrap_or(0);
    tracing::info!(schedule_count, "scheduler loaded");

    // Register nightly Docker cleanup crons from server settings
    match scheduler.register_cleanup_crons().await {
        Ok(0) => tracing::info!("no Docker cleanup crons registered"),
        Ok(n) => tracing::info!(n, "Docker cleanup crons registered"),
        Err(e) => tracing::warn!(error = %e, "failed to register cleanup crons — continuing"),
    }

    // Missed runs (P02.S07): a backup that fell due while the server was off
    // is put once on the queue now, as its cron would have put it (P02.S12),
    // and the channels are told of any other cron that missed its run. Before
    // the scheduler starts, so that no cron fires while the missed runs are
    // told apart from the fired ones.
    match scheduler.catch_up_missed_runs().await {
        Ok(caught_up) => tracing::info!(
            replayed = caught_up.replayed.len(),
            notified = caught_up.notified.len(),
            "caught up the cron runs that fell due while the server was off"
        ),
        Err(e) => tracing::warn!(
            error = %e,
            "could not tell which cron runs fell due while the server was off — continuing"
        ),
    }

    scheduler.start().await.map_err(|e| anyhow::anyhow!("failed to start scheduler: {e}"))?;

    // Share the scheduler with the API layer for live schedule management
    let scheduler_arc = std::sync::Arc::new(scheduler);
    // DST watchdog: re-register tz-aware crons when the instance zone's UTC
    // offset moves (tokio-cron-scheduler 0.15 snapshots the offset at
    // registration; without this, every tz-aware cron fires an hour off
    // after a daylight-saving transition until it is re-saved or restarted).
    scheduler_arc.spawn_dst_watchdog();
    state.scheduler = Some(scheduler_arc.clone());

    // The periodic image update check (APP-020, P05.S11): every five minutes,
    // the same check `POST /applications/image-update/run` starts now.
    oxploy_api::routers::image_update::spawn_poller(state.clone());
    oxploy_api::routers::proxy_ops::spawn_version_check(state.clone());
    // The panel updates itself inside the window its settings name (P16.S04).
    oxploy_api::routers::update::spawn_auto_update(state.clone());

    let app = oxploy_api::app(state).into_make_service_with_connect_info::<std::net::SocketAddr>();

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(bind = %args.bind, "Oxploy server listening");

    // Boot restart notification (plan task 10; upstream
    // sendDokployRestartNotifications). Fire-and-forget: channel fan-out
    // must never block or fail startup — `notify_event` already swallows
    // and logs errors. Detached task, no cancellation concerns.
    let notify_db = db.clone();
    tokio::spawn(async move {
        oxploy_jobs::notify_event(
            &notify_db,
            oxploy_notifications::NotificationEvent::ServerRestart,
            oxploy_notifications::server_restart_message(),
        )
        .await;
    });

    // Periodically reap idle or dead pooled SSH connections and disconnect all
    // pooled sessions on graceful shutdown (EXE-013, P03.S07).
    let (ssh_shutdown_tx, ssh_shutdown_rx) = tokio::sync::watch::channel(false);
    let ssh_reaper = oxploy_infra::ssh::SshPool::global().spawn_reaper(ssh_shutdown_rx);

    // Graceful shutdown (P02.S06). The signal stops the HTTP server and, at
    // the same moment, the queue workers stop claiming. What they are running
    // gets SHUTDOWN_GRACE to finish; after that the pool lets it go, back on
    // the queue, so it runs again when the server comes back.
    let stopper = workers.stopper();
    let shutdown = async move {
        shutdown_signal().await;
        stopper.stop();
    };
    axum::serve(listener, app).with_graceful_shutdown(shutdown).await?;

    let outcome = workers.finish(oxploy_jobs::worker::SHUTDOWN_GRACE).await;
    let _ = ssh_shutdown_tx.send(true);
    let _ = ssh_reaper.await;
    tracing::info!(
        finished = outcome.finished,
        released = outcome.released,
        stuck = outcome.stuck,
        "queue workers stopped"
    );
    tracing::info!("Server shut down gracefully");
    Ok(())
}

/// Ensure the default Traefik static and dynamic config files exist under
/// `{data_dir}/traefik` (boot self-heal, plan task 3).
///
/// `setup_traefik_sync` is only-if-missing for every file, so existing
/// configs (including the `certificatesResolvers` block managed by the
/// dns-provider flow) are never clobbered; it also writes the default
/// `middlewares.yml` and a 0600 `acme.json`. Warn-only on failure.
async fn self_heal_traefik_config(data_dir: &str) {
    let traefik_dir = std::path::Path::new(data_dir).join("traefik");
    let result = tokio::task::spawn_blocking(move || {
        oxploy_traefik::setup::setup_traefik_sync(&traefik_dir)
    })
    .await;

    match result {
        Ok(Ok(())) => tracing::debug!("traefik config self-heal complete"),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "boot self-heal could not write default traefik config — continuing");
        }
        Err(e) => tracing::warn!(error = %e, "boot self-heal task panicked — continuing"),
    }
}

/// Wait for Ctrl+C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %e, "failed to install Ctrl+C handler — shutting down anyway");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to install SIGTERM handler — shutting down anyway");
            }
        }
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
pub fn resolve_admin_dir(explicit: Option<&str>) -> std::path::PathBuf {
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
                let prefix = &url[..=(at_pos + 3 + colon)];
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
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
        // TPL-012: the registry default is the compiled-in Oxploy host
        // (not deployed yet — overridable precisely because of that).
        assert_eq!(args.templates_registry, oxploy_templates::registry::DEFAULT_REGISTRY_URL);
        assert!(args.admin_dir.is_none());
        assert!(!args.no_setup);
    }

    #[test]
    fn serve_args_templates_registry_flag_via_cli() {
        let args = parse_serve(&["--templates-registry", "http://registry.internal:8080"])
            .expect("should parse");
        assert_eq!(args.templates_registry, "http://registry.internal:8080");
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

    // ---- J-2: default-secret guard ----------------------------------------

    fn secret_args(secret: &str, bind: &str, allow: bool) -> ServeArgs {
        ServeArgs {
            bind: bind.to_owned(),
            database_url: "postgres://x".to_owned(),
            secret: secret.to_owned(),
            data_dir: "/tmp".to_owned(),
            admin_dir: None,
            admin_url: "http://localhost:3000".to_owned(),
            templates_registry: oxploy_templates::registry::DEFAULT_REGISTRY_URL.to_owned(),
            no_setup: false,
            allow_default_secret: allow,
        }
    }

    #[test]
    fn default_secret_custom_value_is_silent() {
        let args = secret_args("real-secret", "0.0.0.0:3000", false);
        assert!(default_secret_violation(&args).unwrap().is_none());
    }

    #[test]
    fn default_secret_non_loopback_is_refused() {
        let args = secret_args("change-me-in-production", "0.0.0.0:3000", false);
        let err = default_secret_violation(&args).expect_err("must refuse");
        assert!(err.contains("refusing to boot"), "unexpected message: {err}");
    }

    #[test]
    fn default_secret_non_loopback_with_opt_in_warns() {
        let args = secret_args("change-me-in-production", "0.0.0.0:3000", true);
        assert!(default_secret_violation(&args).unwrap().is_some());
    }

    #[test]
    fn default_secret_loopback_warns() {
        for bind in ["127.0.0.1:3000", "localhost:3000", "[::1]:3000"] {
            let args = secret_args("change-me-in-production", bind, false);
            assert!(
                default_secret_violation(&args).unwrap().is_some(),
                "loopback bind {bind} must warn, not refuse"
            );
        }
    }

    #[test]
    fn is_loopback_bind_rejects_wildcard() {
        assert!(!is_loopback_bind("0.0.0.0:3000"));
        assert!(!is_loopback_bind("192.168.1.4:3000"));
        assert!(is_loopback_bind("127.0.0.1:3000"));
        assert!(is_loopback_bind("localhost:3000"));
        assert!(is_loopback_bind("[::1]:3000"));
    }
}
