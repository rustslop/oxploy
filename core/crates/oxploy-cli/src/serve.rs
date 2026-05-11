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
}

/// Start the HTTP server.
pub async fn run(args: ServeArgs) -> Result<()> {
    let config = AppConfig {
        bind_addr: args.bind.clone(),
        secret: args.secret.clone(),
        data_dir: args.data_dir.clone(),
    };

    tracing::info!("Connecting to database at {}", args.database_url);
    let db = Database::connect(&args.database_url).await?;

    let state = AppState::new(db, config);
    let app = oxploy_api::app(state).into_make_service();

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!("Oxploy server listening on {}", args.bind);

    axum::serve(listener, app).await?;

    Ok(())
}
