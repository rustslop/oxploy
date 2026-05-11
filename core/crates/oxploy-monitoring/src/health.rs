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
            let state = match &inspect.state {
                Some(s) => s,
                None => return HealthStatus::Unknown,
            };

            let health = match &state.health {
                Some(h) => h,
                None => return HealthStatus::Unknown,
            };

            match health.status {
                Some(HealthStatusEnum::HEALTHY) => HealthStatus::Healthy,
                Some(HealthStatusEnum::UNHEALTHY) => {
                    let reason = extract_health_log_summary(health);
                    HealthStatus::Unhealthy(reason)
                }
                Some(HealthStatusEnum::STARTING) => HealthStatus::Starting,
                Some(HealthStatusEnum::NONE) | Some(HealthStatusEnum::EMPTY) | None => {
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
    match &health.log {
        Some(logs) if !logs.is_empty() => {
            let last = logs.last().unwrap(); // safe: we checked len > 0
            let output = last.output.as_deref().unwrap_or("");
            let exit_code = last.exit_code.map(|c| c.to_string()).unwrap_or_default();
            format!("exit={exit_code} {output}")
        }
        _ => {
            let streak = health
                .failing_streak
                .map(|s| s.to_string())
                .unwrap_or_default();
            format!("failing_streak={streak}")
        }
    }
}

/// Check host-level health: memory and disk thresholds.
///
/// Returns `Healthy` if:
/// - More than 10% of memory is free, **and**
/// - More than 5% of disk space is free.
///
/// Otherwise returns `Unhealthy` with a description of what failed.
#[instrument]
pub fn check_host_health() -> MonitorResult<HealthStatus> {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();

    let total_memory = sys.total_memory();
    let used_memory = sys.used_memory();
    let free_memory = total_memory.saturating_sub(used_memory);

    let memory_free_percent = if total_memory > 0 {
        free_memory as f64 / total_memory as f64 * 100.0
    } else {
        100.0
    };

    if memory_free_percent < 10.0 {
        let msg = format!(
            "host memory critically low: {:.1}% free ({} bytes free of {} bytes)",
            memory_free_percent, free_memory, total_memory,
        );
        return Ok(HealthStatus::Unhealthy(msg));
    }

    let mut disk_total: u64 = 0;
    let mut disk_used: u64 = 0;

    let disks = sysinfo::Disks::new_with_refreshed_list();
    for disk in disks.list() {
        let total = disk.total_space();
        let available = disk.available_space();
        disk_total += total;
        disk_used += total.saturating_sub(available);
    }

    let disk_free = disk_total.saturating_sub(disk_used);

    let disk_free_percent = if disk_total > 0 {
        disk_free as f64 / disk_total as f64 * 100.0
    } else {
        100.0
    };

    if disk_free_percent < 5.0 {
        let msg = format!(
            "host disk critically low: {:.1}% free ({} bytes free of {} bytes)",
            disk_free_percent, disk_free, disk_total,
        );
        return Ok(HealthStatus::Unhealthy(msg));
    }

    Ok(HealthStatus::Healthy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_check_host_health_always_succeeds() {
        // On any reasonable dev machine this should pass.
        let result = check_host_health();
        assert!(result.is_ok());
    }
}
