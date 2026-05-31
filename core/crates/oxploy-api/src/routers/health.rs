//! Health check and Prometheus metrics endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;

use crate::state::AppState;

/// Build the health check and metrics router.
///
/// Routes:
/// - `GET /health` -- liveness probe
/// - `GET /ready` -- readiness probe (checks DB)
/// - `GET /metrics` -- Prometheus text exposition format
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/metrics", get(metrics))
}

/// Liveness check -- always returns OK if the process is alive.
async fn health() -> &'static str {
    "ok"
}

/// Readiness check -- returns OK only when DB pool is connected.
async fn ready(State(state): State<AppState>) -> Result<&'static str, StatusCode> {
    if state.db.ping().await.is_ok() { Ok("ok") } else { Err(StatusCode::SERVICE_UNAVAILABLE) }
}

/// Prometheus metrics endpoint.
///
/// Returns all registered metrics in the Prometheus text exposition format.
/// This endpoint is **unauthenticated** so that Prometheus scrapers can
/// access it without credentials.  It only exposes numerical metrics, not
/// any sensitive data.
async fn metrics(State(state): State<AppState>) -> Response {
    match state.metrics.render() {
        Ok(output) => {
            let mut response = Response::new(Body::from(output));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
            );
            response
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to render Prometheus metrics");
            let mut response = Response::new(Body::from(format!(
                "# ERROR: failed to render metrics: {e}\n"
            )));
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            response
        }
    }
}
