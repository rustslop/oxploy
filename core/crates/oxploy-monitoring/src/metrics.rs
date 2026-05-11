//! Metrics collection and aggregation.

/// Container metrics snapshot.
#[derive(Debug, Clone)]
pub struct ContainerMetrics {
    /// Container ID.
    pub container_id: String,
    /// Container name.
    pub name: String,
    /// CPU usage percentage.
    pub cpu_percent: f64,
    /// Memory usage in bytes.
    pub memory_bytes: u64,
    /// Memory limit in bytes.
    pub memory_limit_bytes: u64,
    /// Network I/O bytes received.
    pub network_rx_bytes: u64,
    /// Network I/O bytes sent.
    pub network_tx_bytes: u64,
}

/// Collect metrics for all running containers.
pub async fn collect_all(_docker: &bollard::Docker) -> Vec<ContainerMetrics> {
    // TODO: Use bollard stats API to collect real metrics
    vec![]
}

/// Collect metrics for a single container.
pub async fn collect_one(
    _docker: &bollard::Docker,
    _container_id: &str,
) -> Option<ContainerMetrics> {
    // TODO: Use bollard stats API
    None
}
