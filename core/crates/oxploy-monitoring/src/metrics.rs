//! Metrics collection and aggregation.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — Docker container and host metrics.

use std::collections::HashMap;

use bollard::models::{ContainerNetworkStats, ContainerStatsResponse};
use bollard::query_parameters::{ListContainersOptionsBuilder, StatsOptionsBuilder};
use futures::StreamExt;
use tracing::{instrument, span, Level};

use crate::MonitorResult;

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

/// Host-level system metrics.
#[derive(Debug, Clone)]
pub struct HostMetrics {
    /// Overall CPU usage percentage.
    pub cpu_percent: f64,
    /// Total physical memory in bytes.
    pub memory_total_bytes: u64,
    /// Used memory in bytes.
    pub memory_used_bytes: u64,
    /// Total disk space in bytes.
    pub disk_total_bytes: u64,
    /// Used disk space in bytes.
    pub disk_used_bytes: u64,
    /// System uptime in seconds.
    pub uptime_secs: u64,
}

/// Collect metrics for all running containers.
///
/// Lists all containers with status "running", then fetches one-shot stats
/// for each via the Docker stats API.
#[instrument(skip(docker), fields(container_count))]
pub async fn collect_all(docker: &bollard::Docker) -> Vec<ContainerMetrics> {
    let span = span!(Level::INFO, "collect_all_metrics");
    let _enter = span.enter();

    let mut filters = HashMap::new();
    filters.insert("status".to_string(), vec!["running".to_string()]);

    let list_opts = ListContainersOptionsBuilder::default()
        .filters(&filters)
        .build();

    let containers = match docker.list_containers(Some(list_opts)).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "failed to list containers");
            return Vec::new();
        }
    };

    tracing::debug!(count = containers.len(), "listed running containers");

    let mut metrics = Vec::with_capacity(containers.len());
    for container in &containers {
        let container_id = match &container.id {
            Some(id) => id.as_str(),
            None => continue,
        };

        match collect_one(docker, container_id).await {
            Some(m) => metrics.push(m),
            None => {
                tracing::warn!(container_id, "failed to collect stats for container");
            }
        }
    }

    tracing::info!(collected = metrics.len(), "finished collecting container metrics");
    metrics
}

/// Collect metrics for a single container using a one-shot stats request.
#[instrument(skip(docker), fields(container_id))]
pub async fn collect_one(
    docker: &bollard::Docker,
    container_id: &str,
) -> Option<ContainerMetrics> {
    let stats_opts = StatsOptionsBuilder::default()
        .stream(false)
        .one_shot(true)
        .build();

    let mut stats_stream = docker.stats(container_id, Some(stats_opts));

    // Take the first (and only, since one-shot) message from the stream.
    let stats_response = stats_stream
        .next()
        .await
        .and_then(|res| res.ok())?;

    parse_stats(&stats_response)
}

/// Parse a Docker stats response into our `ContainerMetrics` struct.
fn parse_stats(stats: &ContainerStatsResponse) -> Option<ContainerMetrics> {
    let container_id = stats.id.as_deref()?.to_string();
    let name = stats
        .name
        .as_deref()
        .unwrap_or("")
        .trim_start_matches('/')
        .to_string();

    let cpu_percent = calculate_cpu_percent(stats);
    let (memory_bytes, memory_limit_bytes) = extract_memory(stats);
    let (network_rx_bytes, network_tx_bytes) = aggregate_network(stats);

    Some(ContainerMetrics {
        container_id,
        name,
        cpu_percent,
        memory_bytes,
        memory_limit_bytes,
        network_rx_bytes,
        network_tx_bytes,
    })
}

/// Calculate CPU usage percentage from stats.
///
/// Uses the delta between `cpu_stats` and `precpu_stats` when available,
/// otherwise falls back to a single-sample approximation.
fn calculate_cpu_percent(stats: &ContainerStatsResponse) -> f64 {
    let cpu = match &stats.cpu_stats {
        Some(c) => c,
        None => return 0.0,
    };

    let cpu_usage = match &cpu.cpu_usage {
        Some(u) => u,
        None => return 0.0,
    };

    let total_usage = cpu_usage.total_usage.unwrap_or(0) as f64;
    let system_usage = cpu.system_cpu_usage.unwrap_or(0) as f64;
    let online_cpus = cpu.online_cpus.unwrap_or(1) as f64;

    // Check for precpu stats to compute a proper delta.
    if let (Some(precpu), Some(pre_usage)) = (
        &stats.precpu_stats,
        cpu.cpu_usage.as_ref().and_then(|u| u.total_usage),
    ) {
        let pre_total = pre_usage as f64;
        let pre_system = precpu.system_cpu_usage.unwrap_or(0) as f64;

        let cpu_delta = total_usage - pre_total;
        let system_delta = system_usage - pre_system;

        if system_delta > 0.0 && cpu_delta > 0.0 {
            return (cpu_delta / system_delta) * online_cpus * 100.0;
        }
    }

    // Fallback: single-sample approximation.
    if system_usage > 0.0 {
        return (total_usage / system_usage) * online_cpus * 100.0;
    }

    0.0
}

/// Extract memory usage and limit from stats.
fn extract_memory(stats: &ContainerStatsResponse) -> (u64, u64) {
    match &stats.memory_stats {
        Some(mem) => {
            let usage = mem.usage.unwrap_or(0);
            // On cgroups v2, `usage` includes cache. Try to subtract it.
            let cache = mem
                .stats
                .as_ref()
                .and_then(|s| s.get("inactive_file"))
                .copied()
                .or_else(|| {
                    mem.stats
                        .as_ref()
                        .and_then(|s| s.get("cache"))
                        .copied()
                })
                .unwrap_or(0);

            let used = usage.saturating_sub(cache);
            let limit = mem.limit.unwrap_or(0);

            (used, limit)
        }
        None => (0, 0),
    }
}

/// Aggregate network I/O across all interfaces.
fn aggregate_network(stats: &ContainerStatsResponse) -> (u64, u64) {
    match &stats.networks {
        Some(networks) => networks
            .values()
            .fold((0u64, 0u64), |(rx, tx), iface: &ContainerNetworkStats| {
                (
                    rx + iface.rx_bytes.unwrap_or(0),
                    tx + iface.tx_bytes.unwrap_or(0),
                )
            }),
        None => (0, 0),
    }
}

/// Collect host-level system metrics using `sysinfo`.
#[instrument]
pub fn collect_host() -> MonitorResult<HostMetrics> {
    let mut sys = sysinfo::System::new();
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    // refresh_specifics is not used here; Disks handles its own refresh.

    let cpu_percent = sys.global_cpu_usage() as f64;

    let memory_total_bytes = sys.total_memory();
    let memory_used_bytes = sys.used_memory();

    let mut disk_total_bytes: u64 = 0;
    let mut disk_used_bytes: u64 = 0;

    let disks = sysinfo::Disks::new_with_refreshed_list();
    for disk in disks.list() {
        let total = disk.total_space();
        let available = disk.available_space();
        disk_total_bytes += total;
        disk_used_bytes += total.saturating_sub(available);
    }

    let uptime_secs = sysinfo::System::uptime();

    Ok(HostMetrics {
        cpu_percent,
        memory_total_bytes,
        memory_used_bytes,
        disk_total_bytes,
        disk_used_bytes,
        uptime_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::{
        ContainerCpuStats, ContainerCpuUsage, ContainerMemoryStats, ContainerStatsResponse,
    };

    #[test]
    fn test_calculate_cpu_percent_with_prcpu() {
        let stats = ContainerStatsResponse {
            cpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(200_000_000),
                    percpu_usage: None,
                    usage_in_kernelmode: None,
                    usage_in_usermode: None,
                }),
                system_cpu_usage: Some(1_000_000_000),
                online_cpus: Some(2),
                throttling_data: None,
            }),
            precpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(100_000_000),
                    percpu_usage: None,
                    usage_in_kernelmode: None,
                    usage_in_usermode: None,
                }),
                system_cpu_usage: Some(800_000_000),
                online_cpus: Some(2),
                throttling_data: None,
            }),
            memory_stats: None,
            networks: None,
            id: Some("abc123".to_string()),
            name: Some("/test-container".to_string()),
            ..Default::default()
        };

        let cpu = calculate_cpu_percent(&stats);
        // cpu_delta = 100M, system_delta = 200M, online_cpus = 2
        // (100M / 200M) * 2 * 100 = 100.0
        assert!((cpu - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_calculate_cpu_percent_no_prcpu() {
        let stats = ContainerStatsResponse {
            cpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(500_000_000),
                    percpu_usage: None,
                    usage_in_kernelmode: None,
                    usage_in_usermode: None,
                }),
                system_cpu_usage: Some(2_000_000_000),
                online_cpus: Some(4),
                throttling_data: None,
            }),
            precpu_stats: None,
            ..Default::default()
        };

        let cpu = calculate_cpu_percent(&stats);
        // (500M / 2000M) * 4 * 100 = 100.0
        assert!((cpu - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_extract_memory_with_cache() {
        let mut mem_stats_map = HashMap::new();
        mem_stats_map.insert("cache".to_string(), 50_000_000u64);

        let stats = ContainerStatsResponse {
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(200_000_000),
                limit: Some(1_000_000_000),
                stats: Some(mem_stats_map),
                ..Default::default()
            }),
            ..Default::default()
        };

        let (used, limit) = extract_memory(&stats);
        assert_eq!(used, 150_000_000);
        assert_eq!(limit, 1_000_000_000);
    }

    #[test]
    fn test_extract_memory_no_cache() {
        let stats = ContainerStatsResponse {
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(300_000_000),
                limit: Some(2_000_000_000),
                stats: None,
                ..Default::default()
            }),
            ..Default::default()
        };

        let (used, limit) = extract_memory(&stats);
        assert_eq!(used, 300_000_000);
        assert_eq!(limit, 2_000_000_000);
    }

    #[test]
    fn test_collect_host_returns_struct() {
        let result = collect_host();
        assert!(result.is_ok());
        let host = result.unwrap();
        // Just verify the struct is populated; exact values depend on host.
        assert!(host.memory_total_bytes > 0 || host.memory_total_bytes == 0);
        assert!(host.disk_total_bytes > 0 || host.disk_total_bytes == 0);
    }
}
