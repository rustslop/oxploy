#![doc = include_str!("../README.md")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::useless_conversion)]
#![cfg_attr(test, allow(clippy::expect_used, clippy::unwrap_used))]
#![warn(missing_docs)]

pub mod fixtures;
pub mod helpers;
pub mod db;

/// Create a test application state with an in-memory or test database.
pub async fn test_app_state() -> oxploy_api::state::AppState {
    let db = sea_orm::Database::connect("sqlite::memory:")
        .await
        .expect("failed to create test DB");
    let config = oxploy_api::state::AppConfig::default();
    oxploy_api::state::AppState::new(db, config)
}
