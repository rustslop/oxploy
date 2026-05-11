//! Health check monitoring for services.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — container health inspection.

use bollard::models::HealthStatusEnum;
use tracing::instrument;

use crate::MonitorResult;

/// Health status of a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthStatus {
    /// Service is healthy.
    Healthy,
    /// Service is unhealthy, with an optional reason string.
    Unhealthy(String),
    /// Service health check is starting.
    Starting,
    /// Service health is unknown (no health check configured, or container not found).
    Unknown,
}

/// Check the health of a Docker container by its ID.
///
/// Uses `docker inspect` to read the container's `State.Health.Status`.
/// If no health check is configured, returns `HealthStatus::Unknown`.
#[instrument(skip(docker), fields(container_id))]
pub async fn check_container_health(
    docker: &bollard::Docker,
    container_id: &str,
) -> HealthStatus {
    match docker.inspect_container(container_id, None).await {
        Ok(inspect) => {
            let Some(state) = &inspect.state else {
                return HealthStatus::Unknown;
            };

            let Some(health) = &state.health else {
                return HealthStatus::Unknown;
            };

            match health.status {
                Some(HealthStatusEnum::HEALTHY) => HealthStatus::Healthy,
                Some(HealthStatusEnum::UNHEALTHY) => {
                    let reason = extract_health_log_summary(health);
                    HealthStatus::Unhealthy(reason)
                }
                Some(HealthStatusEnum::STARTING) => HealthStatus::Starting,
                Some(HealthStatusEnum::NONE | HealthStatusEnum::EMPTY) | None => {
                    HealthStatus::Unknown
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                container_id,
                error = %e,
                "failed to inspect container for health check"
            );
            HealthStatus::Unknown
        }
    }
}

/// Extract a short summary from the most recent health check log entry.
fn extract_health_log_summary(health: &bollard::models::Health) -> String {
    if let Some(logs) = &health.log {
        if let Some(last) = logs.last() {
            let output = last.output.as_deref().unwrap_or("");
            let exit_code = last
                .exit_code
                .map(|c| c.to_string())
                .unwrap_or_default();
            return format!("exit={exit_code} {output}");
        }
    }

    let streak = health
        .failing_streak
        .map(|s| s.to_string())
        .unwrap_or_default();
    format!("failing_streak={streak}")
}

/// Check host-level health: memory and disk thresholds.
///
/// Returns `Healthy` if:
/// - More than 10% of memory is free, **and**
/// - More than 5% of disk space is free.
///
/// Otherwise returns `Unhealthy` with a description of what failed.
///
/// # Errors
///
/// Returns `MonitorError::Io` if sysinfo fails to read disk information.
#[instrument]
#[allow(clippy::cast_precision_loss)]
pub fn check_host_health() -> MonitorResult<HealthStatus> {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();

    let total_memory = sys.total_memory();
    let used_memory = sys.used_memory();
    let free_memory = total_memory.saturating_sub(used_memory);

    let memory_free_percent = if total_memory > 0 {
        (free_memory as f64 / total_memory as f64) * 100.0
    } else {
        100.0
    };

    if memory_free_percent < 10.0 {
        let msg = format!(
            "host memory critically low: {memory_free_percent:.1}% free ({free_memory} bytes free of {total_memory} bytes)",
        );
        return Ok(HealthStatus::Unhealthy(msg));
    }

    let disks = sysinfo::Disks::new_with_refreshed_list();
    let (disk_total, disk_used) = disks.list().iter().fold(
        (0u64, 0u64),
        |(total, used), disk| {
            let t = disk.total_space();
            let a = disk.available_space();
            (total + t, used + t.saturating_sub(a))
        },
    );

    let disk_free = disk_total.saturating_sub(disk_used);

    let disk_free_percent = if disk_total > 0 {
        (disk_free as f64 / disk_total as f64) * 100.0
    } else {
        100.0
    };

    if disk_free_percent < 5.0 {
        let msg = format!(
            "host disk critically low: {disk_free_percent:.1}% free ({disk_free} bytes free of {disk_total} bytes)",
        );
        return Ok(HealthStatus::Unhealthy(msg));
    }

    Ok(HealthStatus::Healthy)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_check_host_health_always_succeeds() {
        // On any reasonable dev machine this should pass.
        let result = check_host_health();
        assert!(result.is_ok());
    }
}
