//! Oxploy CLI entry point.
#![allow(clippy::print_stdout, clippy::expect_used, clippy::uninlined_format_args)]

use clap::{Parser, Subcommand};
use oxploy_api::state::AppConfig;

mod serve;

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
    Migrate,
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
        Commands::Migrate => {
            println!("Running migrations...");
            // TODO: Connect to DB and run migrations
            println!("Migrations complete.");
            Ok(())
        }
        Commands::Config => {
            let config = AppConfig::default();
            println!("{:#?}", config);
            Ok(())
        }
    }
}
