//! Test support utilities for Oxploy integration tests.
//!
//! Provides:
//! - SQLite in-memory test databases with pre-created schemas
//! - Testcontainers fixtures for real Postgres integration tests
//! - HTTP test helpers for Axum router tests
//! - Test data fixtures

#![deny(unsafe_code)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::useless_conversion)]
#![cfg_attr(test, allow(clippy::expect_used, clippy::unwrap_used))]
#![warn(missing_docs)]

pub mod containers;
pub mod db;
pub mod fixtures;
pub mod helpers;

/// Create a test application state with an in-memory SQLite database.
pub async fn test_app_state() -> oxploy_api::state::AppState {
    let db = db::create_test_db_core().await;
    oxploy_api::state::AppState::new_test(db)
}
