//! Oxploy CLI entry point.
#![allow(clippy::print_stdout, clippy::expect_used, clippy::uninlined_format_args)]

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
        #[arg(long, env = "DATABASE_URL", default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy")]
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
        #[arg(long, env = "DATABASE_URL", default_value = "postgres://oxploy:oxploy@localhost:5432/oxploy")]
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
            ).await?;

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
    }
}
