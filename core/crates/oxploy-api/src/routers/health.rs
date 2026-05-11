//! Health check endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;

use crate::state::AppState;

/// Build the health check router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
}

/// Liveness check -- always returns OK if the process is alive.
async fn health() -> &'static str {
    "ok"
}

/// Readiness check -- returns OK only when DB pool is connected.
async fn ready(State(state): State<AppState>) -> Result<&'static str, StatusCode> {
    if state.db.ping().await.is_ok() {
        Ok("ok")
    } else {
        Err(StatusCode::SERVICE_UNAVAILABLE)
    }
}
