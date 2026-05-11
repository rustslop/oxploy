//! Health check monitoring for services.

/// Health status of a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthStatus {
    /// Service is healthy.
    Healthy,
    /// Service is unhealthy.
    Unhealthy(String),
    /// Service health is unknown.
    Unknown,
}

/// Check the health of a Docker container by its ID.
pub async fn check_container_health(
    _docker: &bollard::Docker,
    _container_id: &str,
) -> HealthStatus {
    // TODO: Inspect container, check Health field
    HealthStatus::Unknown
}
