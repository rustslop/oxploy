//! Test database utilities.

/// Create a test database connection.
/// Uses SQLite in-memory for unit tests.
pub async fn test_db() -> sea_orm::DatabaseConnection {
    sea_orm::Database::connect("sqlite::memory:")
        .await
        .expect("failed to create test database")
}
