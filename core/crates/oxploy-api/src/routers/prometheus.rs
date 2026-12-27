//! `GET /metrics`: what the panel measures of itself, in the Prometheus text
//! format (OBS-013).

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The content type of the Prometheus text format, version 0.0.4.
const TEXT_FORMAT: &str = "text/plain; version=0.0.4; charset=utf-8";

/// The panel's metrics, behind the gate of a token.
///
/// A scraper comes with an API key in `Authorization: Bearer`, and a session
/// of the admin is taken too. Either must be one that may read the settings,
/// since the numbers are of the whole instance: requests, the jobs the table
/// holds, and the depth of the queue.
///
/// The two families of jobs are read from the `job` table here, on every
/// scrape, so a database that cannot answer fails the scrape (`500`) rather
/// than letting it read a depth that is old.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/metrics",
    operation_id = "prometheus_metrics",
    tag = "prometheus",
    servers((url = "/")),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn metrics(auth: AuthUser, State(state): State<AppState>) -> Result<Response, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;

    let counts = oxploy_jobs::queue::count_jobs_by_kind_and_status(&state.db).await?;
    state.metrics.set_job_counts(
        counts.iter().map(|count| (count.kind.as_str(), count.status.as_str(), count.count)),
    );
    let text = state
        .metrics
        .render()
        .map_err(|e| ApiError::Internal(format!("failed to render the panel's metrics: {e}")))?;

    let mut response = Response::new(Body::from(text));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(TEXT_FORMAT));
    Ok(response)
}
