//! Oxploy CLI entry point.
#![deny(unsafe_code)]
#![allow(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::uninlined_format_args,
    clippy::field_reassign_with_default,
    clippy::needless_update
)]

use clap::{Parser, Subcommand};
use oxploy_api::state::AppConfig;

mod serve;
mod setup;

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
    /// Create the initial admin user.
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
    },
    /// Show current configuration.
    Config,
    /// Reset a user's password. Generates a new random password, hashes it, and updates the DB.
    ResetPassword {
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
    /// Generate and print the OpenAPI JSON spec to stdout.
    Openapi,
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "oxploy=debug,tower_http=debug".into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Serve(args) => serve::run(args).await,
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
        Commands::SetupAdmin { email, password, database_url } => {
            use oxploy_auth::hash_password;
            use oxploy_infra::db::migrations::MigratorTrait;
            use oxploy_infra::db::services::auth;
            use sea_orm::Database;

            let db = Database::connect(&database_url).await?;
            oxploy_infra::db::migrations::Migrator::up(&db, None).await?;

            let password = password.unwrap_or_else(|| {
                use std::io::{self, Write};
                print!("Enter admin password: ");
                io::stdout().flush().expect("flush");
                let mut buf = String::new();
                io::stdin().read_line(&mut buf).expect("read");
                buf.trim().to_owned()
            });

            let hash = hash_password(&password)?;
            let user = auth::create_user(&db, email.clone(), true).await?;
            auth::create_account(
                &db,
                user.id.clone(),
                "credentials".to_owned(),
                ulid::Ulid::new().to_string(),
                Some(hash),
            )
            .await?;

            tracing::info!(user_id = %user.id, email, "Admin user created");
            Ok(())
        }
        Commands::Setup { proxy, data_dir, database_url } => {
            setup::run(&proxy, &data_dir, database_url.as_deref()).await
        }
        Commands::Config => {
            let config = AppConfig::default();
            println!("{:#?}", config);
            Ok(())
        }
        Commands::ResetPassword { email, database_url } => {
            cmd_reset_password(&email, &database_url).await
        }
        Commands::Reset2Fa { email, database_url } => cmd_reset_2fa(&email, &database_url).await,
        Commands::WaitForDb { database_url, timeout_secs, interval_secs } => {
            cmd_wait_for_db(&database_url, timeout_secs, interval_secs).await
        }
        Commands::Openapi => cmd_openapi(),
        Commands::Doctor { data_dir, database_url } => cmd_doctor(&data_dir, &database_url).await,
    }
}

// ---------------------------------------------------------------------------
// reset-password
// ---------------------------------------------------------------------------

/// Generate a random password, hash it, and update the user's credentials account.
async fn cmd_reset_password(email: &str, database_url: &str) -> anyhow::Result<()> {
    use oxploy_auth::hash_password;
    use oxploy_infra::db::services::auth;
    use sea_orm::{ActiveModelTrait, Database, Set};

    tracing::info!(email, "Resetting password for user");

    let db = Database::connect(database_url).await?;
    let user = auth::find_user_by_email(&db, email)
        .await?
        .ok_or_else(|| anyhow::anyhow!("user with email '{email}' not found"))?;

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

/// Print the OpenAPI JSON spec to stdout.
///
/// Uses a placeholder if utoipa schemas have not been wired up yet.
fn cmd_openapi() -> anyhow::Result<()> {
    let spec = serde_json::json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Oxploy API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Self-hosted PaaS platform API"
        },
        "paths": {},
        "components": {
            "schemas": {},
            "securitySchemes": {
                "sessionCookie": {
                    "type": "apiKey",
                    "in": "cookie",
                    "name": "__Host-oxploy_session"
                },
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer"
                }
            }
        }
    });

    println!("{}", serde_json::to_string_pretty(&spec)?);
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

    // Verify by checking whether the migration count matches expectations.
    let result = db
        .query_one(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COUNT(*) as cnt FROM seaql_migrations".to_owned(),
        ))
        .await?;

    if let Some(row) = result {
        let count: i64 = row.try_get_by("cnt")?;
        let expected = 13; // total migrations in Migrator::migrations()
        if count == expected {
            return Ok(());
        }
        anyhow::bail!("{count}/{expected} migrations applied");
    }

    anyhow::bail!("schema_migrations table not found -- run 'oxploy migrate'")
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
                let prefix = &url[..at_pos + 3 + colon + 1];
                let suffix = &url[at_pos + 3 + at_sign..];
                return format!("{prefix}****{suffix}");
            }
        }
    }
    url.to_string()
}
