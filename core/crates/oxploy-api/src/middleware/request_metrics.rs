//! Counts every request the panel answers, for `GET /metrics` (OBS-013).

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use oxploy_monitoring::prometheus_endpoint::{Metrics, UNMATCHED_PATH};
use tracing::instrument;

/// Count one request: by method, by the pattern of the route that answered it
/// and by the status, with how long the panel took.
///
/// `path` is the pattern ([`MatchedPath`]) and not the path that was asked
/// for, so an id in it never becomes a label; a request no route took is
/// counted as [`UNMATCHED_PATH`]. A layer a router was given with `layer`
/// runs after the route was matched, which is what makes the pattern known
/// here.
#[instrument(skip_all)]
pub async fn record_request_metrics(
    State(metrics): State<Arc<Metrics>>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map_or(UNMATCHED_PATH, MatchedPath::as_str)
        .to_owned();
    let start = Instant::now();
    let response = next.run(req).await;
    metrics.observe_request(method.as_str(), &path, response.status().as_u16(), start.elapsed());
    response
}
