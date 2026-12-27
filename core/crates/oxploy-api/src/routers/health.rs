//! Health check endpoints.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use std::time::Duration;

use crate::error::ApiError;
use crate::state::AppState;

/// Build the health check router.
pub fn router() -> Router<AppState> {
    Router::new().route("/health", get(health)).route("/ready", get(ready))
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Liveness check -- always returns OK if the process is alive.
///
/// The status is `degraded`, still with 200, when something the panel needs
/// does not answer or a background task keeps crashing; `problems` names it.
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
async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    let (database, docker) = tokio::join!(database_answers(&state), docker_answers(&state));
    let mut problems = Vec::new();
    if !database {
        problems.push("the database does not answer".to_owned());
    }
    if !docker {
        problems.push("Docker does not answer".to_owned());
    }
    for task in oxploy_jobs::supervision::crash_looping() {
        problems.push(format!("the {task} keeps crashing"));
    }
    Json(serde_json::json!({
        "status": if problems.is_empty() { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "problems": problems,
    }))
}

async fn database_answers(state: &AppState) -> bool {
    matches!(tokio::time::timeout(PROBE_TIMEOUT, state.db.ping()).await, Ok(Ok(())))
}

async fn docker_answers(state: &AppState) -> bool {
    let ping = async {
        match state.resolve_server(None).await {
            Ok(ctx) => ctx.docker().ping().await.is_ok(),
            Err(_) => false,
        }
    };
    tokio::time::timeout(PROBE_TIMEOUT, ping).await.unwrap_or(false)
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
