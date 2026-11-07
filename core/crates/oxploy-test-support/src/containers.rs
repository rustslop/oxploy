//! Shared Postgres for integration tests (P01.S01, features TST-003/TST-004).
//!
//! One Postgres testcontainer is started lazily **per test binary** and shared
//! by every test in it; each test then gets its own schema (see [`db`]).
//! This keeps container startup off the per-test path while still isolating
//! tests from each other.
//!
//! On machines without a Docker daemon (or with a Postgres that must be
//! reused), set `OXPLOY_TEST_DATABASE_URL` to the connection string of a live
//! Postgres; the container path is skipped entirely.

use std::sync::Arc;

use testcontainers::ContainerAsync;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;

/// Environment variable that overrides the testcontainers default with an
/// existing Postgres connection string.
pub const DATABASE_URL_ENV: &str = "OXPLOY_TEST_DATABASE_URL";

/// The one shared Postgres of this test binary.
static SHARED: OnceCell<Arc<PostgresContainer>> = OnceCell::const_new();

/// A running Postgres test container with connection details.
#[derive(Debug)]
pub struct PostgresContainer {
    /// The testcontainers handle. Dropping it removes the container, so the
    /// shared instance keeps it alive for the whole test binary. Never read:
    /// holding it is the point.
    #[allow(dead_code)]
    container: ContainerAsync<Postgres>,
    /// Connection URL for SeaORM.
    connection_string: String,
}

impl PostgresContainer {
    /// Start a new Postgres container.
    ///
    /// Uses the default `postgres:16` image with a random port mapped.
    ///
    /// # Panics
    ///
    /// Panics if the container fails to start.
    pub async fn start() -> Self {
        let container = Postgres::default()
            .with_db_name("oxploy_test")
            .with_user("oxploy")
            .with_password("oxploy_test_password")
            .start()
            .await
            .expect("failed to start Postgres container");

        let host = container.get_host().await.expect("failed to get host");
        let port = container.get_host_port_ipv4(5432).await.expect("failed to get port");

        let connection_string =
            format!("postgres://oxploy:oxploy_test_password@{host}:{port}/oxploy_test");

        Self { container, connection_string }
    }

    /// Get the connection string for SeaORM.
    #[must_use]
    pub fn connection_string(&self) -> &str {
        &self.connection_string
    }

    /// Connect to this Postgres using SeaORM.
    ///
    /// # Panics
    ///
    /// Panics if the connection fails.
    pub async fn connect(&self) -> sea_orm::DatabaseConnection {
        sea_orm::Database::connect(self.connection_string.as_str())
            .await
            .expect("failed to connect to test Postgres")
    }
}

/// The connection string every test in this binary shares.
///
/// Prefers `OXPLOY_TEST_DATABASE_URL`; otherwise starts (once) a Postgres
/// testcontainer, which requires a Docker daemon.
///
/// # Panics
///
/// Panics if the shared container fails to start.
pub async fn shared_database_url() -> String {
    if let Ok(url) = std::env::var(DATABASE_URL_ENV) {
        return url;
    }

    let shared = SHARED.get_or_init(|| async { Arc::new(PostgresContainer::start().await) }).await;

    shared.connection_string().to_owned()
}

/// Run the full migration suite against the given database connection.
///
/// This applies all Oxploy migrations to create the schema.
///
/// # Panics
///
/// Panics if any migration fails.
pub async fn run_migrations(db: &sea_orm::DatabaseConnection) {
    use sea_orm_migration::MigratorTrait;
    oxploy_infra::db::migrations::Migrator::up(db, None).await.expect("failed to run migrations");
}
