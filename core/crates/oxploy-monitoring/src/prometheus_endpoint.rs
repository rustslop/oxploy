//! Prometheus metrics registry and exposition-format renderer.
//!
//! Maps to: dokploy does not have a native Prometheus endpoint (it uses a
//! sidecar `dokploy/monitoring` Go container).  Oxploy embeds the metrics
//! endpoint directly in the API server, exposing application and host-level
//! metrics via the standard Prometheus text exposition format at `GET /metrics`.
//!
//! # Metric families
//!
//! | Family | Type | Labels | Description |
//! |--------|------|--------|-------------|
//! | `oxploy_deployments_total` | Counter | `status` | Total deployments processed |
//! | `oxploy_deployment_duration_seconds` | Histogram | `build_type` | Deployment wall-clock time |
//! | `oxploy_containers_running` | Gauge | — | Currently running containers |
//! | `oxploy_container_cpu_percent` | Gauge | `name`, `id` | Per-container CPU % |
//! | `oxploy_container_memory_bytes` | Gauge | `name`, `id` | Per-container memory usage |
//! | `oxploy_host_cpu_percent` | Gauge | — | Host CPU % |
//! | `oxploy_host_memory_used_bytes` | Gauge | — | Host memory in use |
//! | `oxploy_host_memory_total_bytes` | Gauge | — | Host total memory |
//! | `oxploy_host_disk_used_bytes` | Gauge | — | Host disk in use |
//! | `oxploy_host_disk_total_bytes` | Gauge | — | Host total disk |
//! | `oxploy_http_requests_total` | Counter | `method`, `path`, `status` | HTTP request count |
//! | `oxploy_http_request_duration_seconds` | Histogram | `method`, `path` | HTTP request latency |

use prometheus::{
    Gauge, GaugeVec, HistogramOpts, HistogramVec, IntCounterVec, Opts, Registry, TextEncoder,
};

/// Error type for Prometheus metric operations.
#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    /// Error encoding metrics to text exposition format.
    #[error("metrics encoding error: {0}")]
    Encoding(#[from] prometheus::Error),
}

/// Result type alias for metrics operations.
pub type MetricsResult<T> = Result<T, MetricsError>;

/// Holds all registered Prometheus metrics for the Oxploy application.
///
/// All metrics are registered against a single [`Registry`] so that the
/// exposition endpoint produces one self-contained scrape payload.
#[derive(Debug)]
pub struct Metrics {
    /// The Prometheus registry that owns all metric families.
    pub registry: Registry,

    // -- Deployment metrics --
    /// Total deployments processed, partitioned by outcome (`success` / `failure`).
    pub deployments_total: IntCounterVec,
    /// Deployment wall-clock duration histogram, partitioned by build type.
    pub deployment_duration_seconds: HistogramVec,

    // -- Container metrics --
    /// Number of currently running Docker containers.
    pub containers_running: Gauge,
    /// Per-container CPU usage percentage.
    pub container_cpu_percent: GaugeVec,
    /// Per-container memory usage in bytes.
    pub container_memory_bytes: GaugeVec,

    // -- Host metrics --
    /// Host CPU usage percentage.
    pub host_cpu_percent: Gauge,
    /// Host memory used in bytes.
    pub host_memory_used_bytes: Gauge,
    /// Host total physical memory in bytes.
    pub host_memory_total_bytes: Gauge,
    /// Host disk used in bytes.
    pub host_disk_used_bytes: Gauge,
    /// Host total disk in bytes.
    pub host_disk_total_bytes: Gauge,

    // -- HTTP metrics --
    /// HTTP requests total, partitioned by method, path template, and status code.
    pub http_requests_total: IntCounterVec,
    /// HTTP request latency histogram, partitioned by method and path template.
    pub http_request_duration_seconds: HistogramVec,

    // -- Application metrics --
    /// Total number of registered applications.
    pub applications_total: Gauge,
    /// Total number of registered projects.
    pub projects_total: Gauge,
    /// Total number of registered servers.
    pub servers_total: Gauge,
}

impl Metrics {
    /// Create a new `Metrics` instance with all metric families registered.
    ///
    /// Each metric is registered against the internal [`Registry`] using
    /// a consistent `oxploy_` prefix.
    pub fn new() -> MetricsResult<Self> {
        let registry = Registry::new();

        // -- Deployment metrics --
        let deployments_total = IntCounterVec::new(
            Opts::new("oxploy_deployments_total", "Total deployments processed"),
            &["status"],
        )?;
        registry.register(Box::new(deployments_total.clone()))?;

        let deployment_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "oxploy_deployment_duration_seconds",
                "Deployment wall-clock duration in seconds",
            )
            .buckets(vec![
                5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0,
            ]),
            &["build_type"],
        )?;
        registry.register(Box::new(deployment_duration_seconds.clone()))?;

        // -- Container metrics --
        let containers_running = Gauge::new(
            "oxploy_containers_running",
            "Number of currently running Docker containers",
        )?;
        registry.register(Box::new(containers_running.clone()))?;

        let container_cpu_percent = GaugeVec::new(
            Opts::new("oxploy_container_cpu_percent", "Per-container CPU usage percentage"),
            &["name", "id"],
        )?;
        registry.register(Box::new(container_cpu_percent.clone()))?;

        let container_memory_bytes = GaugeVec::new(
            Opts::new("oxploy_container_memory_bytes", "Per-container memory usage in bytes"),
            &["name", "id"],
        )?;
        registry.register(Box::new(container_memory_bytes.clone()))?;

        // -- Host metrics --
        let host_cpu_percent =
            Gauge::new("oxploy_host_cpu_percent", "Host CPU usage percentage")?;
        registry.register(Box::new(host_cpu_percent.clone()))?;

        let host_memory_used_bytes =
            Gauge::new("oxploy_host_memory_used_bytes", "Host memory used in bytes")?;
        registry.register(Box::new(host_memory_used_bytes.clone()))?;

        let host_memory_total_bytes =
            Gauge::new("oxploy_host_memory_total_bytes", "Host total physical memory in bytes")?;
        registry.register(Box::new(host_memory_total_bytes.clone()))?;

        let host_disk_used_bytes =
            Gauge::new("oxploy_host_disk_used_bytes", "Host disk used in bytes")?;
        registry.register(Box::new(host_disk_used_bytes.clone()))?;

        let host_disk_total_bytes =
            Gauge::new("oxploy_host_disk_total_bytes", "Host total disk in bytes")?;
        registry.register(Box::new(host_disk_total_bytes.clone()))?;

        // -- HTTP metrics --
        let http_requests_total = IntCounterVec::new(
            Opts::new("oxploy_http_requests_total", "Total HTTP requests processed"),
            &["method", "path", "status"],
        )?;
        registry.register(Box::new(http_requests_total.clone()))?;

        let http_request_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "oxploy_http_request_duration_seconds",
                "HTTP request duration in seconds",
            )
            .buckets(vec![
                0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ]),
            &["method", "path"],
        )?;
        registry.register(Box::new(http_request_duration_seconds.clone()))?;

        // -- Application count metrics --
        let applications_total =
            Gauge::new("oxploy_applications_total", "Total number of registered applications")?;
        registry.register(Box::new(applications_total.clone()))?;

        let projects_total =
            Gauge::new("oxploy_projects_total", "Total number of registered projects")?;
        registry.register(Box::new(projects_total.clone()))?;

        let servers_total =
            Gauge::new("oxploy_servers_total", "Total number of registered servers")?;
        registry.register(Box::new(servers_total.clone()))?;

        Ok(Self {
            registry,
            deployments_total,
            deployment_duration_seconds,
            containers_running,
            container_cpu_percent,
            container_memory_bytes,
            host_cpu_percent,
            host_memory_used_bytes,
            host_memory_total_bytes,
            host_disk_used_bytes,
            host_disk_total_bytes,
            http_requests_total,
            http_request_duration_seconds,
            applications_total,
            projects_total,
            servers_total,
        })
    }

    /// Render all registered metrics in the Prometheus text exposition format.
    ///
    /// This is the value that should be returned by the `GET /metrics` endpoint.
    pub fn render(&self) -> MetricsResult<String> {
        let encoder = TextEncoder::new();
        let metric_families = self.registry.gather();
        let output = encoder.encode_to_string(&metric_families)?;
        Ok(output)
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new().expect("Failed to create default Metrics registry")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_metrics_new_creates_registry() {
        let metrics = Metrics::new().expect("should create metrics");
        let output = metrics.render().expect("should render");
        // The output should contain our metric names.
        assert!(output.contains("oxploy_deployments_total"));
        assert!(output.contains("oxploy_containers_running"));
        assert!(output.contains("oxploy_host_cpu_percent"));
        assert!(output.contains("oxploy_http_requests_total"));
        assert!(output.contains("oxploy_applications_total"));
    }

    #[test]
    fn test_default_metrics() {
        let metrics = Metrics::default();
        let output = metrics.render().expect("should render");
        assert!(!output.is_empty());
    }

    #[test]
    fn test_deployment_counter_increment() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics.deployments_total.with_label_values(&["success"]).inc();
        metrics.deployments_total.with_label_values(&["success"]).inc();
        metrics.deployments_total.with_label_values(&["failure"]).inc();

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_deployments_total"));

        // Verify the counters have the correct values.
        let success = metrics.deployments_total.with_label_values(&["success"]).get();
        let failure = metrics.deployments_total.with_label_values(&["failure"]).get();
        assert_eq!(success, 2);
        assert_eq!(failure, 1);
    }

    #[test]
    fn test_deployment_duration_histogram() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics
            .deployment_duration_seconds
            .with_label_values(&["dockerfile"])
            .observe(45.0);
        metrics
            .deployment_duration_seconds
            .with_label_values(&["dockerfile"])
            .observe(120.0);
        metrics
            .deployment_duration_seconds
            .with_label_values(&["nixpacks"])
            .observe(30.0);

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_deployment_duration_seconds"));
        assert!(output.contains("dockerfile"));
        assert!(output.contains("nixpacks"));
    }

    #[test]
    fn test_container_gauges() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics.containers_running.set(5.0);
        metrics
            .container_cpu_percent
            .with_label_values(&["my-app", "abc123"])
            .set(42.5);
        metrics
            .container_memory_bytes
            .with_label_values(&["my-app", "abc123"])
            .set(512_000_000.0);

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_containers_running"));
        assert!(output.contains("oxploy_container_cpu_percent"));
        assert!(output.contains("oxploy_container_memory_bytes"));
    }

    #[test]
    fn test_host_gauges() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics.host_cpu_percent.set(33.7);
        metrics.host_memory_used_bytes.set(4_000_000_000.0);
        metrics.host_memory_total_bytes.set(8_000_000_000.0);
        metrics.host_disk_used_bytes.set(50_000_000_000.0);
        metrics.host_disk_total_bytes.set(100_000_000_000.0);

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_host_cpu_percent"));
        assert!(output.contains("oxploy_host_memory_used_bytes"));
        assert!(output.contains("oxploy_host_disk_total_bytes"));
    }

    #[test]
    fn test_http_request_metrics() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics
            .http_requests_total
            .with_label_values(&["GET", "/api/v1/applications", "200"])
            .inc();
        metrics
            .http_requests_total
            .with_label_values(&["POST", "/api/v1/applications", "201"])
            .inc();

        metrics
            .http_request_duration_seconds
            .with_label_values(&["GET", "/api/v1/applications"])
            .observe(0.05);

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_http_requests_total"));
        assert!(output.contains("oxploy_http_request_duration_seconds"));
    }

    #[test]
    fn test_application_count_gauges() {
        let metrics = Metrics::new().expect("should create metrics");

        metrics.applications_total.set(42.0);
        metrics.projects_total.set(10.0);
        metrics.servers_total.set(3.0);

        let output = metrics.render().expect("should render");
        assert!(output.contains("oxploy_applications_total"));
        assert!(output.contains("oxploy_projects_total"));
        assert!(output.contains("oxploy_servers_total"));
    }

    #[test]
    fn test_render_produces_valid_prometheus_text() {
        let metrics = Metrics::new().expect("should create metrics");

        // Increment some metrics so we get non-zero output.
        metrics.deployments_total.with_label_values(&["success"]).inc_by(100);
        metrics.containers_running.set(7.0);
        metrics.host_cpu_percent.set(55.0);

        let output = metrics.render().expect("should render");

        // Verify the output starts with standard Prometheus HELP/TYPE lines.
        assert!(output.contains("# HELP"));
        assert!(output.contains("# TYPE"));
    }
}
