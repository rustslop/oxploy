//! Testcontainers fixtures for integration tests.
//!
//! Provides Postgres and Docker-in-Docker (DinD) containers for
//! testing real database and Docker operations.

use testcontainers::runners::AsyncRunner;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;

/// A running Postgres test container with connection details.
#[allow(dead_code)]
pub struct PostgresContainer {
    /// The testcontainers handle.
    #[allow(dead_code)]
    container: ContainerAsync<Postgres>,
    /// Connection URL for SeaORM.
    connection_string: String,
}

impl std::fmt::Debug for PostgresContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostgresContainer")
            .field("connection_string", &self.connection_string)
            .finish_non_exhaustive()
    }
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
        let port = container
            .get_host_port_ipv4(5432)
            .await
            .expect("failed to get port");

        let connection_string =
            format!("postgres://oxploy:oxploy_test_password@{host}:{port}/oxploy_test");

        Self {
            container,
            connection_string,
        }
    }

    /// Get the connection string for SeaORM.
    pub fn connection_string(&self) -> &str {
        &self.connection_string
    }

    /// Connect to the Postgres container using SeaORM.
    pub async fn connect(&self) -> sea_orm::DatabaseConnection {
        sea_orm::Database::connect(self.connection_string.as_str())
            .await
            .expect("failed to connect to test Postgres")
    }
}

/// Run the full migration suite against the given database connection.
///
/// This applies all Oxploy migrations to create the schema.
pub async fn run_migrations(db: &sea_orm::DatabaseConnection) {
    use sea_orm_migration::MigratorTrait;
    oxploy_infra::db::migrations::Migrator::up(db, None)
        .await
        .expect("failed to run migrations");
}

/// Create a fully migrated Postgres test database.
///
/// Starts a Postgres container, connects, and runs all migrations.
/// Returns the database connection.
///
/// The container stays alive as long as the returned connection is held.
pub async fn setup_test_db() -> sea_orm::DatabaseConnection {
    let pg = PostgresContainer::start().await;
    let db = pg.connect().await;
    run_migrations(&db).await;
    db
}
