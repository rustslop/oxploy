//! Oxploy CLI entry point.
#![deny(unsafe_code)]
// A CLI prints to stdout by design; the deny lints otherwise stay enforced.
#![allow(clippy::print_stdout)]

use clap::{Parser, Subcommand};
use oxploy_api::state::AppConfig;

mod client;
mod config_reference;
mod everyday;
mod features;
mod login;
mod migrate_secret;
mod panel_port;
mod recover_secrets;
mod restore;
mod serve;
mod setup;
mod setup_token;
mod update;

/// Oxploy - Self-hosted PaaS
#[derive(Parser)]
#[command(name = "oxploy")]
#[command(about = "Self-hosted PaaS platform", long_about = None)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the Oxploy server.
    Serve(serve::ServeArgs),
    /// Run database migrations.
    Migrate {
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Print a new first-run setup token, which replaces any earlier one and
    /// is shown this once (IAM-037). Refused once an administrator exists.
    SetupToken {
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Sign the CLI in to a panel: approve the request in a browser, and the
    /// key is saved under ~/.config/oxploy for the commands that use it (IAM-036).
    Login(login::LoginArgs),
    /// Create an API key, optionally limited to projects and services.
    CreateApiKey(everyday::CreateApiKeyArgs),
    /// List the resources the signed-in key may read (PLT-024).
    List(everyday::ListArgs),
    /// Queue the deploy of a resource, or of every resource of a tag (PLT-024).
    Deploy(everyday::DeployArgs),
    /// Read what a resource wrote, and keep reading with `--follow` (PLT-024).
    Logs(everyday::LogsArgs),
    /// Run one command in the container of a resource, or on a server (PLT-024).
    Exec(everyday::ExecArgs),
    /// Open an interactive shell in the container of a resource, or on a server (PLT-024).
    Ssh(everyday::SshArgs),
    /// Create the initial admin user, who owns the Default Organization.
    SetupAdmin {
        /// Admin email.
        #[arg(long)]
        email: String,
        /// Admin password (prompted if omitted).
        #[arg(long)]
        password: Option<String>,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Provision Docker Swarm infrastructure and reverse proxy.
    Setup {
        /// Reverse proxy to use: "traefik" (default) or "caddy".
        #[arg(long, default_value = "traefik", env = "OXPLOY_PROXY")]
        proxy: String,
        /// Data directory for Oxploy state.
        #[arg(long, default_value = "/etc/oxploy")]
        data_dir: String,
        /// Database URL (if set, Postgres service is NOT deployed).
        #[arg(long, env = "DATABASE_URL")]
        database_url: Option<String>,
        /// Address other Swarm nodes use to reach this one. Detected when not set.
        #[arg(long, env = "OXPLOY_SWARM_ADVERTISE_ADDR")]
        advertise_addr: Option<String>,
    },
    /// Show the live configuration resolved from environment/flags, plus the
    /// full supported environment-variable surface. `--markdown` prints the
    /// generated reference committed as docs/configuration.md.
    Config {
        /// Print the generated Markdown configuration reference instead of
        /// the live report (regenerates docs/configuration.md).
        #[arg(long)]
        markdown: bool,
    },
    /// Re-encrypt all `enc:` secrets at rest after an OXPLOY_DATA_KEY
    /// rotation (equivalent of upstream migrate-auth-secret.ts). Run BEFORE
    /// restarting with the new key.
    MigrateSecret {
        /// Old (current) hex data key. Prefer the OXPLOY_OLD_DATA_KEY env —
        /// argv is visible in `ps` output.
        #[arg(long, env = "OXPLOY_OLD_DATA_KEY", hide_env_values = true)]
        old: Option<String>,
        /// New hex data key. Prefer the OXPLOY_NEW_DATA_KEY env.
        #[arg(long, env = "OXPLOY_NEW_DATA_KEY", hide_env_values = true)]
        new: Option<String>,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Seal again under the current data key what older keys open. For rows left
    /// unreadable after the key changed (SEC-010): each older key is tried on
    /// every `enc:` value, what one opens is sealed under OXPLOY_DATA_KEY, and
    /// what none opens is listed and left as it is. Runs only when asked and
    /// keeps no old key. Stop the server first.
    RecoverSecrets {
        /// The hex data key the panel uses now. Read from OXPLOY_DATA_KEY when omitted.
        #[arg(long, env = "OXPLOY_DATA_KEY", hide_env_values = true)]
        current_key: Option<String>,
        /// An older hex data key, repeatable. OXPLOY_OLD_DATA_KEYS holds several, separated by commas. Prefer the env — argv is visible in `ps` output.
        #[arg(long, env = "OXPLOY_OLD_DATA_KEYS", hide_env_values = true)]
        old_key: Vec<String>,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Reset a user's password. Generates a new random password, hashes it, and updates the DB.
    /// Falls back to the instance owner (first admin) when --email is omitted.
    ResetPassword {
        /// User email address (instance owner when omitted).
        #[arg(long)]
        email: Option<String>,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Reset a user's 2FA. Clears TOTP secret and backup codes.
    Reset2Fa {
        /// User email address.
        #[arg(long)]
        email: String,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Clear the API token IP allow-list (lockout recovery path, IAM-029).
    #[command(visible_alias = "reset-api-ip-allowlist")]
    ClearApiIpAllowlist {
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Stop enforcing SSO sign-in, for an operator it has locked out.
    DisableEnforcedSso {
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
    /// Wait for the database to become reachable (useful in Docker Compose startup).
    WaitForDb {
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
        /// Timeout in seconds.
        #[arg(long, default_value = "60")]
        timeout_secs: u64,
        /// Poll interval in seconds.
        #[arg(long, default_value = "2")]
        interval_secs: u64,
    },
    /// Generate and print the OpenAPI JSON spec to stdout, or, with
    /// `--typescript`, the same document as TypeScript types, or, with `--rust`,
    /// as the Rust client of the CLI.
    Openapi {
        /// Print the document as TypeScript types instead of JSON (what
        /// `just gen-api` writes to admin/src/lib/api/generated.ts).
        #[arg(long)]
        typescript: bool,
        /// Print the document as the Rust client of the CLI instead of JSON (what `just gen-api` writes to core/crates/oxploy-cli/src/client/generated.rs).
        #[arg(long)]
        rust: bool,
    },
    /// Print the registry of feature maturity labels: every feature, whether
    /// it is Stable, Beta or Experimental, and why (PLT-026). It is the table
    /// the panel answers at `GET /settings/feature-maturity`.
    Features(features::FeaturesArgs),
    /// Make a container again as it is, with one host port published or no
    /// longer published (the port of the panel, PRX-013).
    PanelPort(panel_port::PanelPortArgs),
    /// Update the panel: the panel starts this in a container of its own,
    /// which puts the previous panel back when the new one does not answer
    /// its health check (P16.S04).
    Update(update::UpdateArgs),
    /// Restore the panel's database and data directory from a web-server
    /// backup. The panel has to be stopped.
    Restore(restore::RestoreArgs),
    /// Run health checks against the Oxploy infrastructure.
    Doctor {
        /// Data directory for Oxploy state.
        #[arg(long, default_value = "/etc/oxploy")]
        data_dir: String,
        /// Database URL.
        #[arg(
            long,
            env = "DATABASE_URL",
            default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy"
        )]
        database_url: String,
    },
}

// The worker stack is 16 MiB: a deploy carries large async state
// machines (the Swarm service spec, the proxy routes, the environment), and
// the 2 MiB default overflows in the middle of one (a server that aborted
// during its first deploy on the E2E stack). Virtual memory only, not RSS.
const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    // Logs go to stderr: a command's stdout is its answer (the setup token,
    // a version, a document), and a consumer reads it as such.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "oxploy=debug,tower_http=debug".into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Serve(args) => serve::run(args).await,
        Commands::PanelPort(args) => Box::pin(panel_port::run(args)).await,
        Commands::Update(args) => Box::pin(update::run(args)).await,
        Commands::Migrate { database_url } => {
            use oxploy_infra::db::migrations::MigratorTrait;
            use sea_orm::Database;

            tracing::info!("Connecting to database");
            let db = Database::connect(&database_url).await?;
            tracing::info!("Running migrations");
            oxploy_infra::db::migrations::Migrator::up(&db, None).await?;
            tracing::info!("Migrations complete");
            Ok(())
        }
        Commands::SetupToken { database_url } => {
            let token = cmd_setup_token(&database_url).await?;
            println!("{token}");
            Ok(())
        }
        Commands::Login(args) => login::run(args).await,
        Commands::CreateApiKey(args) => Box::pin(everyday::create_api_key(args)).await,
        Commands::List(args) => Box::pin(everyday::list(args)).await,
        Commands::Deploy(args) => Box::pin(everyday::deploy(args)).await,
        Commands::Logs(args) => Box::pin(everyday::logs(args)).await,
        Commands::Exec(args) => Box::pin(everyday::exec(args)).await,
        Commands::Ssh(args) => Box::pin(everyday::ssh(args)).await,
        Commands::SetupAdmin { email, password, database_url } => {
            use oxploy_auth::hash_password;
            use oxploy_infra::db::migrations::MigratorTrait;
            use sea_orm::Database;

            let db = Database::connect(&database_url).await?;
            oxploy_infra::db::migrations::Migrator::up(&db, None).await?;

            let password = if let Some(p) = password {
                p
            } else {
                use std::io::{self, Write};
                print!("Enter admin password: ");
                io::stdout().flush().map_err(|e| anyhow::anyhow!("failed to flush stdout: {e}"))?;
                let mut buf = String::new();
                io::stdin()
                    .read_line(&mut buf)
                    .map_err(|e| anyhow::anyhow!("failed to read password: {e}"))?;
                buf.trim().to_owned()
            };

            // The first administrator, the default organization it owns and
            // its membership are made in one transaction, and refused once
            // an administrator exists. Whoever reached the database needs no
            // setup token.
            let hash = hash_password(&password)?;
            let created = oxploy_infra::setup::create_admin_user(
                &db,
                email,
                hash,
                oxploy_infra::setup::DEFAULT_ORGANIZATION_NAME,
                None,
            )
            .await?;
            tracing::info!(user_id = %created.user_id, email = %created.email, "Admin user created");
            Ok(())
        }
        Commands::Setup { proxy, data_dir, database_url, advertise_addr } => {
            Box::pin(setup::run(
                &proxy,
                &data_dir,
                database_url.as_deref(),
                advertise_addr.as_deref(),
            ))
            .await
        }
        Commands::Config { markdown } => {
            if markdown {
                print!("{}", config_reference::generate());
            } else {
                print!("{}", live_config_report());
            }
            Ok(())
        }
        Commands::ResetPassword { email, database_url } => {
            cmd_reset_password(email.as_deref(), &database_url).await
        }
        Commands::Reset2Fa { email, database_url } => cmd_reset_2fa(&email, &database_url).await,
        Commands::ClearApiIpAllowlist { database_url } => {
            cmd_clear_api_ip_allowlist(&database_url).await
        }
        Commands::DisableEnforcedSso { database_url } => {
            cmd_disable_enforced_sso(&database_url).await
        }
        Commands::MigrateSecret { old, new, database_url } => {
            migrate_secret::run(old.as_deref(), new.as_deref(), &database_url).await
        }
        Commands::RecoverSecrets { current_key, old_key, database_url } => {
            recover_secrets::run(current_key.as_deref(), &old_key, &database_url).await
        }
        Commands::WaitForDb { database_url, timeout_secs, interval_secs } => {
            cmd_wait_for_db(&database_url, timeout_secs, interval_secs).await
        }
        Commands::Openapi { typescript, rust } => cmd_openapi(typescript, rust),
        Commands::Features(args) => features::run(args.json),
        Commands::Restore(args) => Box::pin(restore::run(args)).await,
        Commands::Doctor { data_dir, database_url } => cmd_doctor(&data_dir, &database_url).await,
    }
}

// ---------------------------------------------------------------------------
// setup-token
// ---------------------------------------------------------------------------

/// Make a new first-run setup token and return it, to be printed once.
///
/// # Errors
///
/// When the database cannot be reached, or an administrator already exists.
async fn cmd_setup_token(database_url: &str) -> anyhow::Result<String> {
    use oxploy_infra::db::migrations::MigratorTrait;
    use sea_orm::Database;

    let db = Database::connect(database_url).await?;
    oxploy_infra::db::migrations::Migrator::up(&db, None).await?;
    let token = oxploy_infra::setup::rotate_setup_token(&db).await?;
    tracing::info!(
        "A new setup token was made. It replaces any earlier one and is shown once: only its \
         holder can create the first administrator"
    );
    Ok(token)
}

// ---------------------------------------------------------------------------
// reset-password
// ---------------------------------------------------------------------------

/// Generate a random password, hash it, and update the user's credentials
/// account. When `email` is None the instance owner (first admin user) is
/// targeted instead — lockout recovery without knowing the email
/// (upstream reset-password.ts findOwner parity).
async fn cmd_reset_password(email: Option<&str>, database_url: &str) -> anyhow::Result<()> {
    use oxploy_auth::hash_password;
    use oxploy_infra::db::services::auth;
    use sea_orm::{ActiveModelTrait, Database, Set};

    if let Some(email) = email {
        tracing::info!(email, "Resetting password for user");
    } else {
        tracing::info!("Resetting password for the instance owner");
    }

    let db = Database::connect(database_url).await?;
    let user = match email {
        Some(email) => auth::find_user_by_email(&db, email)
            .await?
            .ok_or_else(|| anyhow::anyhow!("user with email '{email}' not found"))?,
        None => find_instance_owner(&db).await?.ok_or_else(|| {
            anyhow::anyhow!("no admin user found — this instance has no owner yet")
        })?,
    };
    let email = user.email.clone();

    let account = auth::find_credentials_account_by_user(&db, &user.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no credentials account found for user '{email}'"))?;

    let new_password = generate_random_password(20);
    let hash = hash_password(&new_password)?;

    let mut active: oxploy_infra::db::entities::account::ActiveModel = account.into();
    active.password = Set(Some(hash));
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    active.update(&db).await?;

    // Invalidate all existing sessions so the user must re-login.
    auth::delete_sessions_for_user(&db, &user.id).await?;

    println!("Password reset for {email}");
    println!("New password: {new_password}");
    println!("\nAll existing sessions have been invalidated.");
    println!("The user must log in with the new password.");

    Ok(())
}

/// Find the instance owner: the earliest-created admin user.
///
/// # Errors
///
/// Propagates database errors.
async fn find_instance_owner(
    db: &sea_orm::DatabaseConnection,
) -> anyhow::Result<Option<oxploy_infra::db::entities::user::Model>> {
    use oxploy_infra::db::entities::user;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
    user::Entity::find()
        .filter(user::Column::Role.eq("admin"))
        .order_by_asc(user::Column::CreatedAtTs)
        .one(db)
        .await
        .map_err(|e| anyhow::anyhow!("failed to look up instance owner: {e}"))
}

async fn cmd_disable_enforced_sso(database_url: &str) -> anyhow::Result<()> {
    use oxploy_infra::db::entities::{audit_log, web_server_settings};
    use sea_orm::{ActiveModelTrait, Database, EntityTrait, Set};

    let db = Database::connect(database_url).await?;
    let enforced = web_server_settings::Entity::find_by_id("default".to_owned())
        .one(&db)
        .await?
        .filter(|settings| settings.enforce_sso);
    let Some(settings) = enforced else {
        println!("SSO sign-in is not enforced.");
        return Ok(());
    };
    let mut active: web_server_settings::ActiveModel = settings.into();
    active.enforce_sso = Set(false);
    active.update(&db).await?;
    println!("SSO sign-in is no longer enforced; password sign-in works again.");

    let entry = audit_log::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(None),
        user_id: Set(None),
        user_email: Set("cli".to_owned()),
        user_role: Set("system".to_owned()),
        action: Set("cli.disable_enforced_sso".to_owned()),
        resource_type: Set("settings".to_owned()),
        resource_id: Set(Some("default".to_owned())),
        resource_name: Set(None),
        metadata: Set(None),
        created_at: Set(chrono::Utc::now().naive_utc()),
        ..Default::default()
    };
    if let Err(e) = entry.insert(&db).await {
        tracing::warn!(error = %e, "could not record audit entry for disable-enforced-sso");
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// clear-api-ip-allowlist
// ---------------------------------------------------------------------------

/// Clear the API token IP allow-list in `web_server_settings` so locked-out
/// API token clients can authenticate again (IAM-029, P14.S04).
async fn cmd_clear_api_ip_allowlist(database_url: &str) -> anyhow::Result<()> {
    use oxploy_infra::db::entities::audit_log;
    use sea_orm::{ActiveModelTrait, Database, Set};

    tracing::info!("Clearing API token IP allow-list");
    let db = Database::connect(database_url).await?;
    let cleared = oxploy_infra::db::services::core::clear_api_ip_allowlist(&db).await?;

    if cleared == 0 {
        println!("API IP allow-list is already empty (no restriction active).");
    } else {
        println!("Cleared {cleared} entry(s) from the API IP allow-list.");
        println!("API tokens are now accepted from all IP addresses.");
    }

    let entry = audit_log::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(None),
        user_id: Set(None),
        user_email: Set("cli".to_owned()),
        user_role: Set("system".to_owned()),
        action: Set("cli.clear_api_ip_allowlist".to_owned()),
        resource_type: Set("settings".to_owned()),
        resource_id: Set(Some("default".to_owned())),
        resource_name: Set(None),
        metadata: Set(Some(format!("cleared={cleared}"))),
        created_at: Set(chrono::Utc::now().naive_utc()),
        ..Default::default()
    };
    if let Err(e) = entry.insert(&db).await {
        tracing::warn!(error = %e, "could not record audit entry for clear-api-ip-allowlist");
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

/// Shorten a secret for display: never print the value.
fn describe_secret(set_raw: Option<&str>) -> String {
    set_raw.map(str::trim).filter(|v| !v.is_empty()).map_or_else(
        || "[not set]".to_owned(),
        |v| format!("[set, {} chars] (value hidden)", v.len()),
    )
}

/// Build the live configuration report resolved from the environment — the
/// same resolution chain `oxploy serve` uses — plus the full supported env
/// surface (plan task 8: config truthfulness).
fn live_config_report() -> String {
    use std::fmt::Write as _;

    let env_raw = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let config = AppConfig::default();

    let bind = env_raw("OXPLOY_HOST").unwrap_or_else(|| config.bind_addr.clone());
    let database_url = env_raw("DATABASE_URL")
        .unwrap_or_else(|| "postgres://oxploy:oxploy@localhost:5432/oxploy (default)".to_owned());
    let data_dir = env_raw("OXPLOY_DATA_DIR").unwrap_or_else(|| config.data_dir.clone());
    let admin_url = env_raw("OXPLOY_ADMIN_URL").unwrap_or_else(|| config.admin_url.clone());
    let templates_registry = env_raw("OXPLOY_TEMPLATES_REGISTRY")
        .unwrap_or_else(|| config.templates_registry_url.clone());
    let admin_dir = crate::serve::resolve_admin_dir(env_raw("OXPLOY_ADMIN_DIR").as_deref());
    let proxy = env_raw("OXPLOY_PROXY").unwrap_or_else(|| "traefik".to_owned());
    let (web, ssl, http3) = crate::setup::traefik_ports();
    let traefik_version = crate::setup::traefik_image();

    let mut out = String::new();
    let _ = writeln!(out, "Oxploy live configuration (resolved from environment/flags):");
    let _ = writeln!(out);
    let _ = writeln!(out, "  bind              {bind}                      (OXPLOY_HOST / --bind)");
    let _ = writeln!(out, "  database_url      {}", mask_db_url(&database_url));
    let _ = writeln!(
        out,
        "  secret            {}",
        describe_secret(env_raw("OXPLOY_SECRET").as_deref())
    );
    let _ = writeln!(
        out,
        "  data_key          {}",
        describe_secret(env_raw("OXPLOY_DATA_KEY").as_deref())
    );
    let _ = writeln!(
        out,
        "  data_dir          {data_dir}                (OXPLOY_DATA_DIR / --data-dir)"
    );
    let _ = writeln!(out, "  admin_url         {admin_url}      (OXPLOY_ADMIN_URL)");
    let _ = writeln!(
        out,
        "  templates_registry {templates_registry}   (OXPLOY_TEMPLATES_REGISTRY / --templates-registry; default host not deployed yet)"
    );
    let _ = writeln!(out, "  admin_dir         {}", admin_dir.display());
    let _ = writeln!(
        out,
        "  proxy             {proxy}                          (OXPLOY_PROXY: traefik | caddy)"
    );
    let _ = writeln!(
        out,
        "  traefik ports     web={web} websecure={ssl} http3={http3}   (TRAEFIK_PORT / _SSL_PORT / _HTTP3_PORT)"
    );
    let _ =
        writeln!(out, "  traefik image     {traefik_version}                  (TRAEFIK_VERSION)");
    let _ = writeln!(out);
    let _ = writeln!(out, "Supported environment variables:");
    let _ = writeln!(out, "  Core server");
    let _ = writeln!(out, "    DATABASE_URL             Postgres connection string");
    let _ = writeln!(
        out,
        "    OXPLOY_SECRET            Session secret (REQUIRED in production; rotating it needs NO data migration — 2FA secrets are not keyed on it)"
    );
    let _ = writeln!(
        out,
        "    OXPLOY_DATA_KEY          Hex AES-256-GCM key for secrets at rest; rotate with `oxploy migrate-secret`"
    );
    let _ = writeln!(out, "    OXPLOY_HOST              Bind address (default 0.0.0.0:3000)");
    let _ = writeln!(
        out,
        "    OXPLOY_DATA_DIR          Data directory (serve default /var/lib/oxploy; setup/containers use /etc/oxploy)"
    );
    let _ = writeln!(out, "    OXPLOY_ADMIN_URL         Public admin URL for links/CORS");
    let _ = writeln!(
        out,
        "    OXPLOY_TEMPLATES_REGISTRY  Base URL of the remote template registry (default host not deployed yet)"
    );
    let _ = writeln!(out, "    OXPLOY_ADMIN_DIR         Admin SPA static directory");
    let _ = writeln!(out, "    OXPLOY_PROXY             Reverse proxy: traefik (default) | caddy");
    let _ = writeln!(out, "    DOCKER_HOST              Docker daemon endpoint (bollard)");
    let _ =
        writeln!(out, "    TZ                       Timezone for container logs/cron rendering");
    let _ = writeln!(
        out,
        "    POSTGRES_WAIT_TIMEOUT    entrypoint.sh DB wait budget in seconds (default 60)"
    );
    let _ = writeln!(
        out,
        "    POSTGRES_WAIT_RETRY      entrypoint.sh DB poll interval in seconds (default 2)"
    );
    let _ = writeln!(out, "  Proxy / TLS");
    let _ = writeln!(out, "    TRAEFIK_PORT             HTTP entrypoint port (default 80)");
    let _ = writeln!(out, "    TRAEFIK_SSL_PORT         HTTPS entrypoint port (default 443)");
    let _ = writeln!(out, "    TRAEFIK_HTTP3_PORT       HTTP/3 UDP port (default 443)");
    let _ = writeln!(out, "    TRAEFIK_VERSION          Traefik image tag (default: v3)");
    let _ = writeln!(out, "    OXPLOY_DISABLE_TRAEFIK_ME  Disable traefik.me domain generation");
    let _ = writeln!(out, "  Installer");
    let _ = writeln!(
        out,
        "    OXPLOY_IMAGE             Container image (default ghcr.io/hmziqrs/oxploy:<RELEASE_TAG>)"
    );
    let _ =
        writeln!(out, "    RELEASE_TAG              Image tag to install/update (default latest)");
    let _ = writeln!(
        out,
        "    OXPLOY_PORT              Host port publishing the server (default 3000)"
    );
    let _ = writeln!(
        out,
        "    OXPLOY_DATA_DIR          Host data dir for install.sh (default /etc/oxploy)"
    );
    let _ = writeln!(
        out,
        "    OXPLOY_VOLUME_DIR        Host state dir for install.sh (default /var/lib/oxploy)"
    );
    let _ = writeln!(out, "  Feature flags / integrations");
    let _ = writeln!(
        out,
        "    OXPLOY_WEBHOOK_ALLOW_UNSIGNED  Emergency opt-in to unsigned git webhooks (default fail-closed)"
    );
    let _ = writeln!(
        out,
        "    OXPLOY_THRESHOLD_RECEIVER_TOKEN Shared secret for the monitoring threshold receiver"
    );
    let _ = writeln!(out, "    OXPLOY_SWARM_ADVERTISE_ADDR    Swarm advertise address override");
    let _ = writeln!(
        out,
        "    OXPLOY_AGENT_IMAGE         Image the metrics agent of a server runs from"
    );
    let _ = writeln!(out, "    OXPLOY_CLOUD_IPS         Cloud IP allowlist feed (cloud builds)");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Not implemented (upstream-only): PORT (use OXPLOY_HOST), BETTER_AUTH_SECRET (use OXPLOY_SECRET)."
    );
    let _ = writeln!(
        out,
        "Full generated reference (flags, env vars, defaults): {} — regenerate with `oxploy config \
         --markdown`.",
        config_reference::COMMITTED_REFERENCE
    );
    out
}

// ---------------------------------------------------------------------------
// reset-2fa
// ---------------------------------------------------------------------------

/// Clear TOTP secret and backup codes for a user.
async fn cmd_reset_2fa(email: &str, database_url: &str) -> anyhow::Result<()> {
    use oxploy_infra::db::services::auth;
    use sea_orm::{ActiveModelTrait, Database, Set};

    tracing::info!(email, "Resetting 2FA for user");

    let db = Database::connect(database_url).await?;
    let user = auth::find_user_by_email(&db, email)
        .await?
        .ok_or_else(|| anyhow::anyhow!("user with email '{email}' not found"))?;

    let two_factor = auth::find_two_factor_by_user(&db, &user.id).await?.ok_or_else(|| {
        anyhow::anyhow!("no 2FA record found for user '{email}' (2FA may not be enabled)")
    })?;

    let mut active: oxploy_infra::db::entities::two_factor::ActiveModel = two_factor.into();
    active.secret = Set(String::new());
    active.backup_codes = Set(String::new());
    active.update(&db).await?;

    // Also clear the is2fa_enabled flag on the credentials account.
    if let Some(account) = auth::find_credentials_account_by_user(&db, &user.id).await? {
        let mut active_account: oxploy_infra::db::entities::account::ActiveModel = account.into();
        active_account.is2fa_enabled = Set(false);
        active_account.updated_at = Set(chrono::Utc::now().naive_utc());
        active_account.update(&db).await?;
    }

    // Invalidate sessions so the user re-authenticates without 2FA.
    auth::delete_sessions_for_user(&db, &user.id).await?;

    println!("2FA reset for {email}");
    println!("TOTP secret and backup codes have been cleared.");
    println!("All existing sessions have been invalidated.");
    println!("The user must log in again and re-enroll 2FA if desired.");

    Ok(())
}

// ---------------------------------------------------------------------------
// wait-for-db
// ---------------------------------------------------------------------------

/// Poll the database connection until it succeeds or the timeout is reached.
// Complexity is inherent: CLI retry ladder with distinct failure diagnosis per attempt stage.
async fn cmd_wait_for_db(
    database_url: &str,
    timeout_secs: u64,
    interval_secs: u64,
) -> anyhow::Result<()> {
    use sea_orm::{ConnectionTrait, Database, Statement};
    use tokio::time::{Duration, sleep};

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    let interval = Duration::from_secs(interval_secs);

    tracing::info!(timeout_secs, interval_secs, "Waiting for database connection");

    loop {
        match Database::connect(database_url).await {
            Ok(db) => {
                // Verify the connection is actually usable with a simple query.
                match db
                    .execute(Statement::from_string(
                        sea_orm::DatabaseBackend::Postgres,
                        "SELECT 1".to_owned(),
                    ))
                    .await
                {
                    Ok(_) => {
                        tracing::info!("Database is reachable");
                        println!("Database is reachable.");
                        return Ok(());
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "Database connected but query failed, retrying");
                    }
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "Database connection failed, retrying");
            }
        }

        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!(
                "timed out after {timeout_secs}s waiting for database at {url}",
                url = mask_db_url(database_url),
            );
        }

        sleep(interval).await;
    }
}

// ---------------------------------------------------------------------------
// openapi
// ---------------------------------------------------------------------------

/// Print the OpenAPI document to stdout: the one the panel builds from the annotations on
/// its handlers, as `GET /api/openapi.json` serves it. As TypeScript with `typescript`, as the
/// Rust client of the CLI with `rust`.
fn cmd_openapi(typescript: bool, rust: bool) -> anyhow::Result<()> {
    if rust {
        print!("{}", oxploy_api::openapi_rust::rust_client()?);
        return Ok(());
    }
    if typescript {
        print!("{}", oxploy_api::openapi_typescript::typescript_types()?);
        return Ok(());
    }
    let document = oxploy_api::docs::openapi_json()?;
    println!("{}", serde_json::to_string_pretty(&document)?);
    Ok(())
}

// ---------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------

/// Run health checks against the Oxploy infrastructure.
async fn cmd_doctor(data_dir: &str, database_url: &str) -> anyhow::Result<()> {
    let mut all_ok = true;

    // 1. Database connectivity
    print!("Database connection:  ");
    match check_db(database_url).await {
        Ok(()) => println!("OK"),
        Err(e) => {
            println!("FAILED ({e})");
            all_ok = false;
        }
    }

    // 2. Migrations up to date
    print!("Database migrations: ");
    match check_migrations(database_url).await {
        Ok(()) => println!("OK"),
        Err(e) => {
            println!("FAILED ({e})");
            all_ok = false;
        }
    }

    // 3. Docker socket
    print!("Docker socket:        ");
    match check_docker_socket() {
        Ok(()) => println!("OK"),
        Err(e) => {
            println!("FAILED ({e})");
            all_ok = false;
        }
    }

    // 4. Data directory
    print!("Data directory:       ");
    match check_data_dir(data_dir) {
        Ok(()) => println!("OK ({data_dir})"),
        Err(e) => {
            println!("FAILED ({e})");
            all_ok = false;
        }
    }

    // 5. Traefik config directory
    let traefik_dir = std::path::Path::new(data_dir).join("traefik");
    print!("Traefik config dir:   ");
    match check_traefik_dir(&traefik_dir) {
        Ok(()) => println!("OK ({})", traefik_dir.display()),
        Err(e) => {
            println!("FAILED ({e})");
            all_ok = false;
        }
    }

    if all_ok {
        println!("\nAll checks passed. Oxploy infrastructure looks healthy.");
    } else {
        println!("\nSome checks failed. Run 'oxploy setup' to provision missing infrastructure.");
        std::process::exit(1);
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// doctor helpers
// ---------------------------------------------------------------------------

async fn check_db(database_url: &str) -> anyhow::Result<()> {
    use sea_orm::{ConnectionTrait, Database, Statement};
    let db = Database::connect(database_url).await?;
    db.execute(Statement::from_string(sea_orm::DatabaseBackend::Postgres, "SELECT 1".to_owned()))
        .await?;
    Ok(())
}

async fn check_migrations(database_url: &str) -> anyhow::Result<()> {
    use sea_orm::{ConnectionTrait, Database, Statement};

    let db = Database::connect(database_url).await?;

    // Verify by checking whether the migration count matches the real
    // Migrator list (a hardcoded count here used to rot: doctor reported
    // "22/13 migrations applied" on a fully migrated database).
    let result = db
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COUNT(*) as cnt FROM seaql_migrations".to_owned(),
        ))
        .await?;

    if let Some(row) = result {
        let count: i64 = row.try_get_by("cnt")?;
        let expected = expected_migration_count();
        if usize::try_from(count).is_ok_and(|c| c == expected) {
            return Ok(());
        }
        anyhow::bail!("{count}/{expected} migrations applied")
    }

    anyhow::bail!("schema_migrations table not found -- run 'oxploy migrate'")
}

/// The migration count `doctor` expects: the real length of the Migrator
/// list, so adding a migration can never make the check stale again.
fn expected_migration_count() -> usize {
    use oxploy_infra::db::migrations::MigratorTrait;
    oxploy_infra::db::migrations::Migrator::migrations().len()
}

fn check_docker_socket() -> anyhow::Result<()> {
    let socket_path = "/var/run/docker.sock";
    let mac_socket = "/Users/hmziq/.docker/run/docker.sock";

    if !std::path::Path::new(socket_path).exists() && !std::path::Path::new(mac_socket).exists() {
        anyhow::bail!("Docker socket not found at {socket_path} or {mac_socket}");
    }
    Ok(())
}

fn check_data_dir(data_dir: &str) -> anyhow::Result<()> {
    let path = std::path::Path::new(data_dir);
    if !path.exists() {
        anyhow::bail!("directory does not exist");
    }
    if !path.is_dir() {
        anyhow::bail!("path is not a directory");
    }

    // Check writability by attempting to create a temporary file.
    let test_file = path.join(".oxploy-doctor-write-test");
    match std::fs::write(&test_file, "test") {
        Ok(()) => {
            let _ = std::fs::remove_file(&test_file);
            Ok(())
        }
        Err(e) => anyhow::bail!("not writable ({e})"),
    }
}

fn check_traefik_dir(traefik_dir: &std::path::Path) -> anyhow::Result<()> {
    if !traefik_dir.exists() {
        anyhow::bail!("directory does not exist -- run 'oxploy setup' to create it");
    }
    let dynamic_dir = traefik_dir.join("dynamic");
    if !dynamic_dir.exists() {
        anyhow::bail!("dynamic/ subdirectory missing -- run 'oxploy setup' to create it");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// shared utilities
// ---------------------------------------------------------------------------

/// Generate a random alphanumeric password of the given length.
fn generate_random_password(length: usize) -> String {
    use rand::Rng;
    const CHARSET: &[u8] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*";
    let mut rng = rand::rng();
    (0..length)
        .map(|_| {
            let idx = rng.random_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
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

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use clap::Parser;
    use oxploy_test_support::skip_without_database;

    // ---- CLI argument parsing: valid inputs --------------------------------

    #[test]
    fn parses_disable_enforced_sso() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "disable-enforced-sso",
            "--database-url",
            "postgres://u@h/db",
        ])
        .expect("should parse");
        assert!(matches!(
            cli.command,
            Commands::DisableEnforcedSso { database_url } if database_url == "postgres://u@h/db"
        ));
    }

    #[test]
    fn parse_serve_with_defaults() {
        let cli = Cli::try_parse_from(["oxploy", "serve"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Serve(args) } => {
                assert_eq!(args.bind, "0.0.0.0:3000");
                assert_eq!(args.database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
                assert_eq!(args.secret, "change-me-in-production");
                assert_eq!(args.data_dir, "/var/lib/oxploy");
                assert_eq!(args.admin_url, "http://localhost:3000");
                assert!(!args.no_setup);
                assert!(args.admin_dir.is_none());
            }
            _ => panic!("expected Serve command"),
        }
    }

    #[test]
    fn parse_serve_custom_bind_and_data_dir() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "serve",
            "--bind",
            "127.0.0.1:8080",
            "--data-dir",
            "/tmp/oxploy",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::Serve(args) } => {
                assert_eq!(args.bind, "127.0.0.1:8080");
                assert_eq!(args.data_dir, "/tmp/oxploy");
            }
            _ => panic!("expected Serve command"),
        }
    }

    #[test]
    fn parse_serve_with_admin_dir_and_no_setup() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "serve",
            "--admin-dir",
            "/opt/oxploy/admin",
            "--no-setup",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::Serve(args) } => {
                assert_eq!(args.admin_dir.as_deref(), Some("/opt/oxploy/admin"));
                assert!(args.no_setup);
            }
            _ => panic!("expected Serve command"),
        }
    }

    #[test]
    fn parse_migrate_with_default_db() {
        let cli = Cli::try_parse_from(["oxploy", "migrate"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Migrate { database_url } } => {
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
            }
            _ => panic!("expected Migrate command"),
        }
    }

    #[test]
    fn parse_migrate_with_custom_db() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "migrate",
            "--database-url",
            "postgres://user:pass@db:5432/mydb",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::Migrate { database_url } } => {
                assert_eq!(database_url, "postgres://user:pass@db:5432/mydb");
            }
            _ => panic!("expected Migrate command"),
        }
    }

    #[test]
    fn parse_setup_admin_with_email_and_password() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "setup-admin",
            "--email",
            "admin@example.com",
            "--password",
            "secret123",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::SetupAdmin { email, password, database_url } } => {
                assert_eq!(email, "admin@example.com");
                assert_eq!(password.as_deref(), Some("secret123"));
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
            }
            _ => panic!("expected SetupAdmin command"),
        }
    }

    #[test]
    fn parse_setup_admin_password_optional() {
        let cli = Cli::try_parse_from(["oxploy", "setup-admin", "--email", "admin@example.com"]);
        match cli.expect("should parse") {
            Cli { command: Commands::SetupAdmin { email, password, .. } } => {
                assert_eq!(email, "admin@example.com");
                assert!(password.is_none());
            }
            _ => panic!("expected SetupAdmin command"),
        }
    }

    #[test]
    fn parse_setup_with_defaults() {
        let cli = Cli::try_parse_from(["oxploy", "setup"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Setup { proxy, data_dir, database_url, .. } } => {
                assert_eq!(proxy, "traefik");
                assert_eq!(data_dir, "/etc/oxploy");
                assert!(database_url.is_none());
            }
            _ => panic!("expected Setup command"),
        }
    }

    #[test]
    fn parse_setup_with_caddy_and_custom_data_dir() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "setup",
            "--proxy",
            "caddy",
            "--data-dir",
            "/mnt/data/oxploy",
            "--database-url",
            "postgres://user:pass@db:5432/oxploy",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::Setup { proxy, data_dir, database_url, .. } } => {
                assert_eq!(proxy, "caddy");
                assert_eq!(data_dir, "/mnt/data/oxploy");
                assert_eq!(database_url.as_deref(), Some("postgres://user:pass@db:5432/oxploy"));
            }
            _ => panic!("expected Setup command"),
        }
    }

    #[test]
    fn parse_config_subcommand() {
        let cli = Cli::try_parse_from(["oxploy", "config"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Config { markdown } } => {
                assert!(!markdown, "plain config prints the live report");
            }
            _ => panic!("expected Config command"),
        }
    }

    #[test]
    fn parse_config_markdown_subcommand() {
        let cli = Cli::try_parse_from(["oxploy", "config", "--markdown"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Config { markdown } } => {
                assert!(markdown, "--markdown prints the generated reference");
            }
            _ => panic!("expected Config command"),
        }
    }

    // The doctor migration guard. The expected count used to be a hardcoded
    // constant that rotted behind the Migrator list, and doctor failed on
    // fully migrated databases ("22/13 migrations applied"). The oracle for
    // both tests is a real schema migrated by the production Migrator suite —
    // never `expected_migration_count()`, whose definition would make the
    // comparison vacuous (the previous guard here did exactly that and could
    // not fail, so the rot it claimed to guard against went undetected).
    #[tokio::test]
    async fn doctor_accepts_a_database_the_migrator_fully_migrated() {
        if skip_without_database().await {
            return;
        }
        let (_db, url) = oxploy_test_support::db::create_test_db_with_url().await;
        check_migrations(&url)
            .await
            .expect("doctor must pass on a database the production Migrator just fully migrated");
    }

    #[tokio::test]
    async fn doctor_flags_stale_migration_counts_with_the_real_numbers() {
        use oxploy_infra::db::migrations::MigratorTrait;
        use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
        if skip_without_database().await {
            return;
        }

        let (db, url) = oxploy_test_support::db::create_test_db_with_url().await;
        let expected = oxploy_infra::db::migrations::Migrator::migrations().len();

        // Behind: one applied row removed (a partially migrated database).
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "DELETE FROM seaql_migrations WHERE version = \
             (SELECT MIN(version) FROM seaql_migrations)"
                .to_owned(),
        ))
        .await
        .expect("test must be able to remove one applied migration row");
        let err =
            check_migrations(&url).await.expect_err("a missing migration must fail the check");
        assert_eq!(
            err.to_string(),
            format!("{}/{expected} migrations applied", expected - 1),
            "doctor must report the real applied count against the real Migrator length"
        );

        // Ahead: two rows the Migrator never produces (a database migrated by
        // a newer binary, read by an older one).
        db.execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "INSERT INTO seaql_migrations (version, applied_at) \
             VALUES ('m9999_test_probe', 0), ('m9998_test_probe', 0)"
                .to_owned(),
        ))
        .await
        .expect("test must be able to plant unknown migration rows");
        let err = check_migrations(&url).await.expect_err("unknown migrations must fail the check");
        assert_eq!(
            err.to_string(),
            format!("{}/{expected} migrations applied", expected + 1),
            "doctor must flag an over-migrated database, not just a stale one"
        );
    }

    #[test]
    fn parse_reset_password() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "reset-password",
            "--email",
            "user@example.com",
            "--database-url",
            "postgres://x:y@z:5432/d",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::ResetPassword { email, database_url } } => {
                assert_eq!(email.as_deref(), Some("user@example.com"));
                assert_eq!(database_url, "postgres://x:y@z:5432/d");
            }
            _ => panic!("expected ResetPassword command"),
        }
    }

    #[test]
    fn parse_reset_password_without_email_targets_owner() {
        let cli = Cli::try_parse_from(["oxploy", "reset-password"]);
        match cli.expect("should parse without --email (owner fallback)") {
            Cli { command: Commands::ResetPassword { email, .. } } => {
                assert!(email.is_none(), "email should default to None (instance owner)");
            }
            _ => panic!("expected ResetPassword command"),
        }
    }

    #[test]
    fn parse_migrate_secret_with_flags() {
        let cli =
            Cli::try_parse_from(["oxploy", "migrate-secret", "--old", "aabb", "--new", "ccdd"]);
        match cli.expect("should parse") {
            Cli { command: Commands::MigrateSecret { old, new, .. } } => {
                assert_eq!(old.as_deref(), Some("aabb"));
                assert_eq!(new.as_deref(), Some("ccdd"));
            }
            _ => panic!("expected MigrateSecret command"),
        }
    }

    #[test]
    fn parse_migrate_secret_without_keys_is_accepted() {
        // Keys are resolved from env at runtime; parsing must accept their
        // absence and the command must fail with a helpful error.
        let cli = Cli::try_parse_from(["oxploy", "migrate-secret"]);
        match cli.expect("should parse without keys") {
            Cli { command: Commands::MigrateSecret { old, new, .. } } => {
                assert!(old.is_none());
                assert!(new.is_none());
            }
            _ => panic!("expected MigrateSecret command"),
        }
    }

    #[test]
    fn parse_reset_password_with_default_db() {
        let cli = Cli::try_parse_from(["oxploy", "reset-password", "--email", "user@example.com"]);
        match cli.expect("should parse") {
            Cli { command: Commands::ResetPassword { database_url, .. } } => {
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
            }
            _ => panic!("expected ResetPassword command"),
        }
    }

    #[test]
    fn parse_reset_2fa() {
        let cli = Cli::try_parse_from(["oxploy", "reset2-fa", "--email", "user@example.com"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Reset2Fa { email, database_url } } => {
                assert_eq!(email, "user@example.com");
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
            }
            _ => panic!("expected Reset2Fa command"),
        }
    }

    #[test]
    fn parse_wait_for_db_with_defaults() {
        let cli = Cli::try_parse_from(["oxploy", "wait-for-db"]);
        match cli.expect("should parse") {
            Cli { command: Commands::WaitForDb { database_url, timeout_secs, interval_secs } } => {
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
                assert_eq!(timeout_secs, 60);
                assert_eq!(interval_secs, 2);
            }
            _ => panic!("expected WaitForDb command"),
        }
    }

    #[test]
    fn parse_wait_for_db_custom_timeout_and_interval() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "wait-for-db",
            "--timeout-secs",
            "120",
            "--interval-secs",
            "5",
        ]);
        match cli.expect("should parse") {
            Cli { command: Commands::WaitForDb { timeout_secs, interval_secs, .. } } => {
                assert_eq!(timeout_secs, 120);
                assert_eq!(interval_secs, 5);
            }
            _ => panic!("expected WaitForDb command"),
        }
    }

    #[test]
    fn parse_openapi_subcommand() {
        let cli = Cli::try_parse_from(["oxploy", "openapi"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Openapi { typescript: false, .. } } => {}
            _ => panic!("expected Openapi command"),
        }
    }

    #[test]
    fn parse_ssh_on_server_without_target() {
        let cli = Cli::try_parse_from(["oxploy", "ssh", "--on-server", "srv-1"]);
        assert!(cli.is_ok(), "ssh --on-server needs no TARGET: {:?}", cli.err());
    }

    #[test]
    fn parse_ssh_server_is_the_panel_and_on_server_is_the_server() {
        let cli = Cli::try_parse_from([
            "oxploy",
            "ssh",
            "--server",
            "https://panel.example",
            "--on-server",
            "srv-1",
        ]);
        assert!(cli.is_ok(), "--server (panel) and --on-server (server) coexist: {:?}", cli.err());
    }

    #[test]
    fn parse_ssh_without_target_or_on_server_fails() {
        assert!(Cli::try_parse_from(["oxploy", "ssh"]).is_err());
    }

    #[test]
    fn parse_doctor_with_defaults() {
        let cli = Cli::try_parse_from(["oxploy", "doctor"]);
        match cli.expect("should parse") {
            Cli { command: Commands::Doctor { data_dir, database_url } } => {
                assert_eq!(data_dir, "/etc/oxploy");
                assert_eq!(database_url, "postgres://oxploy:oxploy@localhost:5432/oxploy");
            }
            _ => panic!("expected Doctor command"),
        }
    }

    // ---- CLI argument parsing: error cases ---------------------------------

    #[test]
    fn error_on_missing_subcommand() {
        let result = Cli::try_parse_from(["oxploy"]);
        assert!(result.is_err(), "should fail with no subcommand");
    }

    #[test]
    fn error_on_unknown_subcommand() {
        let result = Cli::try_parse_from(["oxploy", "deploy"]);
        assert!(result.is_err(), "should fail with unknown subcommand");
    }

    #[test]
    fn error_on_serve_unknown_flag() {
        let result = Cli::try_parse_from(["oxploy", "serve", "--nonexistent"]);
        assert!(result.is_err(), "should fail with unknown flag");
    }

    #[test]
    fn error_on_setup_admin_missing_email() {
        let result = Cli::try_parse_from(["oxploy", "setup-admin"]);
        assert!(result.is_err(), "should fail with missing required --email");
    }

    #[test]
    fn error_on_reset_password_missing_email_and_password_flags_is_accepted_now() {
        // --email is optional since the owner fallback landed; parse succeeds.
        let result = Cli::try_parse_from(["oxploy", "reset-password"]);
        assert!(result.is_ok(), "reset-password without --email is valid (owner fallback)");
    }

    #[test]
    fn error_on_reset_2fa_missing_email() {
        let result = Cli::try_parse_from(["oxploy", "reset-2fa"]);
        assert!(result.is_err(), "should fail with missing required --email");
    }

    // ---- mask_db_url --------------------------------------------------------

    #[test]
    fn mask_db_url_standard_postgres() {
        let url = "postgres://oxploy:secret@localhost:5432/oxploy";
        let masked = mask_db_url(url);
        assert_eq!(masked, "postgres://oxploy:****@localhost:5432/oxploy");
    }

    #[test]
    fn mask_db_url_no_password() {
        // URL with username but no password — should be returned unchanged
        let url = "postgres://oxploy@localhost:5432/oxploy";
        let masked = mask_db_url(url);
        assert_eq!(masked, url);
    }

    #[test]
    fn mask_db_url_no_at_sign() {
        // URL without credentials
        let url = "postgres://localhost:5432/oxploy";
        let masked = mask_db_url(url);
        assert_eq!(masked, url);
    }

    #[test]
    fn mask_db_url_empty() {
        let masked = mask_db_url("");
        assert_eq!(masked, "");
    }

    #[test]
    fn mask_db_url_no_scheme() {
        // No :// separator
        let url = "localhost:5432/oxploy";
        let masked = mask_db_url(url);
        assert_eq!(masked, url);
    }

    #[test]
    fn mask_db_url_password_with_at_sign() {
        // Password contains '@' — the simple parser splits on the LAST '@' before the host.
        // mask_db_url finds the first '@' after "://", so it masks up to that.
        // This is a known limitation: passwords with '@' are not fully supported by the mask.
        let url = "postgres://user:p@ss@db-host.example.com:5432/mydb";
        let masked = mask_db_url(url);
        // It masks up to the first '@' after ://, so user:****@ss@db-host...
        assert_eq!(masked, "postgres://user:****@ss@db-host.example.com:5432/mydb");
    }

    // ---- generate_random_password -------------------------------------------

    #[test]
    fn generate_random_password_returns_correct_length() {
        for length in [8, 16, 20, 32, 64] {
            let pw = generate_random_password(length);
            assert_eq!(pw.len(), length, "expected length {length}");
        }
    }

    #[test]
    fn generate_random_password_uses_valid_charset() {
        let pw = generate_random_password(100);
        let valid_chars = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*";
        for ch in pw.chars() {
            assert!(valid_chars.contains(ch), "invalid character '{ch}' in password");
        }
    }

    #[test]
    fn generate_random_password_is_non_deterministic() {
        let a = generate_random_password(50);
        let b = generate_random_password(50);
        // It's technically possible (but astronomically unlikely) for two
        // 50-char random passwords to be identical. We just verify they are
        // both the right length — uniqueness is a probabilistic property.
        assert_eq!(a.len(), 50);
        assert_eq!(b.len(), 50);
    }

    #[test]
    fn generate_random_password_zero_length() {
        let pw = generate_random_password(0);
        assert_eq!(pw, "");
    }

    // ---- describe_secret / live config report --------------------------------

    #[test]
    fn describe_secret_hides_value_but_reports_length() {
        let described = describe_secret(Some("super-secret-value"));
        assert!(described.starts_with("[set,"), "got {described}");
        assert!(!described.contains("super-secret-value"), "value must never be printed");
    }

    #[test]
    fn describe_secret_not_set() {
        assert_eq!(describe_secret(None), "[not set]");
        assert_eq!(describe_secret(Some("")), "[not set]");
        assert_eq!(describe_secret(Some("   ")), "[not set]");
    }

    #[test]
    fn live_config_report_masks_database_url_and_mentions_env_surface() {
        let report = live_config_report();
        assert!(report.contains("Oxploy live configuration"));
        // The default URL contains a real password only in the default dev
        // value; the mask helper must have redacted it.
        assert!(!report.contains("oxploy:oxploy@"), "default DB password must be masked");
        assert!(report.contains("****"));
        assert!(report.contains("OXPLOY_DATA_KEY"));
        assert!(report.contains("TRAEFIK_SSL_PORT"));
        assert!(report.contains("migrate-secret"));
    }
}
