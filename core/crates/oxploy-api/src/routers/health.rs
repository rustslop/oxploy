//! Health check endpoints.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;

use crate::error::ApiError;
use crate::state::AppState;

/// Build the health check router.
pub fn router() -> Router<AppState> {
    Router::new().route("/health", get(health)).route("/ready", get(ready))
}

/// Liveness check -- always returns OK if the process is alive.
///
/// The response body carries the server version so install.sh update flows
/// and container orchestrators can verify which build is running
/// (cli-install plan task 4).
#[utoipa::path(
    get,
    path = "/health",
    operation_id = "health_health",
    tag = "health",
    responses((status = OK, body = Object)),
)]
async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Readiness check -- returns OK only when DB pool is connected.
///
/// J-58 (run 6): the failure half used to be a bare 503 status with an empty
/// text/plain body; it now carries the same RFC 9457 problem shape as every
/// other handler (status code unchanged, probes are unaffected).
#[utoipa::path(
    get,
    path = "/ready",
    operation_id = "health_ready",
    tag = "health",
    responses((status = OK, content_type = "text/plain")),
)]
async fn ready(State(state): State<AppState>) -> Result<&'static str, ApiError> {
    if state.db.ping().await.is_ok() {
        Ok("ok")
    } else {
        Err(ApiError::Unavailable("database is not ready".into()))
    }
}
