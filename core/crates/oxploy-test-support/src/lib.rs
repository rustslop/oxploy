//! Test support utilities for Oxploy integration tests.
//!
//! Provides:
//! - Real Postgres test databases: one shared container per test binary, one
//!   schema per test, created through the production migrations (P01.S01)
//! - HTTP test helpers for Axum router tests
//! - Test data fixtures

#![deny(unsafe_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![warn(missing_docs)]

pub mod containers;
pub mod db;
pub mod fixtures;
pub mod helpers;
mod janitor;

pub use containers::{skip_without_database, skip_without_docker};

/// Create a test application state on a fully migrated Postgres schema.
pub async fn test_app_state() -> oxploy_api::state::AppState {
    let db = db::create_test_db_core().await;
    oxploy_api::state::AppState::new_test(db)
}
