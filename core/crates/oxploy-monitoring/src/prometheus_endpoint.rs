//! What the panel measures of itself, in the Prometheus text format (OBS-013).
//!
//! [`Metrics`] is one registry of four families, all that the panel knows
//! without asking a server:
//!
//! | Family | Type | Labels | What it says |
//! |---|---|---|---|
//! | `oxploy_http_requests_total` | counter | `method`, `path`, `status` | Requests the panel answered. `path` is the pattern of the route, not the path asked for, so an id never becomes a label. |
//! | `oxploy_http_request_duration_seconds` | histogram | `method`, `path` | How long the panel took to answer. |
//! | `oxploy_job_queue_depth` | gauge | `status` | Jobs in the queue: `queued`, `running` or `cancel_requested`. |
//! | `oxploy_jobs` | gauge | `kind`, `status` | Jobs the `job` table holds by kind and by state. The table keeps every job, so a state that ends a job only grows. |
//!
//! The two families of jobs are set from a reading of the `job` table each
//! time, with [`Metrics::set_job_counts`], so a scrape answers what the queue
//! holds then and not a count kept beside it.
//!
//! `GET /metrics` (`oxploy-api`) answers [`Metrics::render`], behind the gate
//! of a token: an API key a scraper sends in the `Authorization` header.
//!
//! [`Metrics::new`] fails where the crate does, on a family that cannot be
//! made or registered. The names here are constants and the registry is new,
//! so neither happens.

use std::time::Duration;

use prometheus::{
    GaugeVec, HistogramOpts, HistogramVec, IntCounterVec, Opts, Registry, TextEncoder,
};

/// The states of a job that is in the queue, as `oxploy_job_queue_depth`
/// names them: those of `oxploy_jobs::queue::IN_QUEUE`.
pub const QUEUE_DEPTH_STATUSES: [&str; 3] = ["queued", "running", "cancel_requested"];

/// The `path` of a request that matched no route.
pub const UNMATCHED_PATH: &str = "unmatched";

/// Error of a Prometheus metric operation.
#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    /// A family could not be made or registered, or the text could not be
    /// encoded.
    #[error("metrics error: {0}")]
    Prometheus(#[from] prometheus::Error),
}

/// Result of a Prometheus metric operation.
pub type MetricsResult<T> = Result<T, MetricsError>;

/// The registry of the panel's own metrics.
#[derive(Debug)]
pub struct Metrics {
    registry: Registry,
    http_requests_total: IntCounterVec,
    http_request_duration_seconds: HistogramVec,
    job_queue_depth: GaugeVec,
    jobs: GaugeVec,
}

impl Metrics {
    /// A new registry with its four families registered.
    ///
    /// # Errors
    ///
    /// Returns [`MetricsError::Prometheus`] if a family cannot be made or
    /// registered.
    pub fn new() -> MetricsResult<Self> {
        let registry = Registry::new();

        let http_requests_total = IntCounterVec::new(
            Opts::new("oxploy_http_requests_total", "Requests the panel answered"),
            &["method", "path", "status"],
        )?;
        registry.register(Box::new(http_requests_total.clone()))?;

        let http_request_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "oxploy_http_request_duration_seconds",
                "Time the panel took to answer a request",
            )
            .buckets(vec![0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0]),
            &["method", "path"],
        )?;
        registry.register(Box::new(http_request_duration_seconds.clone()))?;

        let job_queue_depth = GaugeVec::new(
            Opts::new("oxploy_job_queue_depth", "Jobs in the queue by state"),
            &["status"],
        )?;
        registry.register(Box::new(job_queue_depth.clone()))?;

        let jobs = GaugeVec::new(
            Opts::new("oxploy_jobs", "Jobs the job table holds by kind and state"),
            &["kind", "status"],
        )?;
        registry.register(Box::new(jobs.clone()))?;

        Ok(Self {
            registry,
            http_requests_total,
            http_request_duration_seconds,
            job_queue_depth,
            jobs,
        })
    }

    /// Count one request the panel answered with `status`, and how long it
    /// took.
    pub fn observe_request(&self, method: &str, path: &str, status: u16, duration: Duration) {
        self.http_requests_total.with_label_values(&[method, path, &status.to_string()]).inc();
        self.http_request_duration_seconds
            .with_label_values(&[method, path])
            .observe(duration.as_secs_f64());
    }

    /// Set the two families of jobs from a reading of the `job` table: each
    /// `(kind, status)` with the number of rows the table holds.
    ///
    /// Every state of the queue is set, so one the reading does not name reads
    /// `0`. A `(kind, status)` the reading does not name is left as it was:
    /// the table does not lose a job, so a pair that was named once is named
    /// again.
    pub fn set_job_counts<'a>(&self, rows: impl IntoIterator<Item = (&'a str, &'a str, i64)>) {
        let mut depth = [0_f64; 3];
        for (kind, status, count) in rows {
            let value = gauge_value(count);
            self.jobs.with_label_values(&[kind, status]).set(value);
            if let Some(slot) =
                QUEUE_DEPTH_STATUSES.iter().position(|queue_status| *queue_status == status)
            {
                depth[slot] += value;
            }
        }
        for (status, value) in QUEUE_DEPTH_STATUSES.iter().zip(depth) {
            self.job_queue_depth.with_label_values(&[status]).set(value);
        }
    }

    /// Every family in the Prometheus text format, version 0.0.4.
    ///
    /// # Errors
    ///
    /// Returns [`MetricsError::Prometheus`] if the text cannot be encoded.
    pub fn render(&self) -> MetricsResult<String> {
        Ok(TextEncoder::new().encode_to_string(&self.registry.gather())?)
    }
}

/// A count of rows as a gauge reads it: never below zero.
#[allow(clippy::cast_precision_loss)] // a number of rows, exact in an f64 up to 2^53
fn gauge_value(count: i64) -> f64 {
    count.max(0) as f64
}
