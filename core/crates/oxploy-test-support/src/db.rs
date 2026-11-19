//! Test database utilities (P01.S01, features TST-003/TST-004).
//!
//! Integration tests run on **real Postgres**: one shared container (or the
//! `OXPLOY_TEST_DATABASE_URL` server) per test binary, and **one schema per
//! test**, created fresh and fully migrated through the production migration
//! suite. There is no SQLite anywhere — the hand-written SQLite DDL this file
//! used to carry had already drifted from the real migrations, which is the
//! gap TST-003/TST-004 exist to close.

#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU64, Ordering};

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

use crate::containers;

/// Per-process schema sequence, so every test gets a unique schema name even
/// when several test binaries share one external Postgres.
static SCHEMA_SEQ: AtomicU64 = AtomicU64::new(0);

/// Create a fresh, **empty** schema on the shared Postgres of this test
/// binary.
///
/// Same `search_path` pinning as [`create_test_db`], but no migrations
/// applied — for tests that drive the migration suite itself (the
/// upgrade-path test starts from an older migration set).
///
/// # Panics
///
/// Panics if the shared Postgres cannot be reached.
pub async fn create_empty_schema() -> DatabaseConnection {
    create_empty_schema_with_url().await.0
}

/// A fresh, **empty** schema on the shared Postgres, plus the URL that
/// reaches it.
///
/// The URL carries the same `search_path` pinning as the returned connection,
/// so code under test that connects by URL string (the CLI's `doctor` and
/// `migrate`, for example) lands in this schema and not another test's.
///
/// # Panics
///
/// Panics if the shared Postgres cannot be reached.
async fn create_empty_schema_with_url() -> (DatabaseConnection, String) {
    let base = containers::shared_database_url().await;
    let schema = format!("t_{}_{}", std::process::id(), SCHEMA_SEQ.fetch_add(1, Ordering::Relaxed));

    let admin =
        sea_orm::Database::connect(&base).await.expect("failed to connect to test Postgres");
    admin
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(r#"CREATE SCHEMA "{schema}""#),
        ))
        .await
        .expect("failed to create test schema");
    admin.close().await.expect("failed to release admin connection");

    // The `options` startup parameter pins `search_path` to the test schema
    // for every pooled connection, so migrations and queries cannot leak into
    // another test's schema.
    let separator = if base.contains('?') { '&' } else { '?' };
    let url = format!("{base}{separator}options=-c%20search_path%3D{schema}");

    let db = sea_orm::Database::connect(&url).await.expect("failed to connect to test schema");
    (db, url)
}

/// Create a fully migrated Postgres test database and the URL that reaches
/// it.
///
/// Same as [`create_test_db`], for code under test that connects by URL
/// string instead of sharing the connection.
///
/// # Panics
///
/// Panics if the shared Postgres cannot be reached or a migration fails.
pub async fn create_test_db_with_url() -> (DatabaseConnection, String) {
    let (db, url) = create_empty_schema_with_url().await;
    containers::run_migrations(&db).await;
    (db, url)
}

/// Create a fully migrated Postgres test database: a fresh schema on the
/// shared Postgres of this test binary, with every production migration
/// applied.
///
/// # Panics
///
/// Panics if the shared Postgres cannot be reached or a migration fails.
pub async fn create_test_db() -> DatabaseConnection {
    let db = create_empty_schema().await;
    containers::run_migrations(&db).await;
    db
}

/// Create a fully migrated Postgres test database (auth tables included).
///
/// Historically this built a hand-written SQLite subset of the schema; it now
/// returns the same fully migrated schema as [`create_test_db`], because the
/// subset was exactly where drift hid. Kept as a named wrapper for existing
/// call sites.
pub async fn create_test_db_auth() -> DatabaseConnection {
    create_test_db().await
}

/// Create a fully migrated Postgres test database (auth + core tables).
///
/// See [`create_test_db_auth`] for why this is no longer a SQLite subset.
pub async fn create_test_db_core() -> DatabaseConnection {
    create_test_db().await
}

/// Create a fully migrated Postgres test database (auth + core + infra
/// tables).
///
/// See [`create_test_db_auth`] for why this is no longer a SQLite subset.
pub async fn create_test_db_infra() -> DatabaseConnection {
    create_test_db().await
}
