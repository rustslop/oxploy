//! Metrics collection and aggregation.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — Docker container and host metrics.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use bollard::models::ContainerStatsResponse;
use bollard::query_parameters::{ListContainersOptionsBuilder, StatsOptionsBuilder};
use futures::StreamExt;
use tokio::sync::Mutex as AsyncMutex;
use tracing::{Level, instrument, span};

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

/// Collect metrics for all running containers, one after another through
/// [`collect_one`], which takes Docker about a second a container.
#[instrument(skip(docker), fields(container_count))]
pub async fn collect_all(docker: &bollard::Docker) -> Vec<ContainerMetrics> {
    let span = span!(Level::INFO, "collect_all_metrics");
    let _enter = span.enter();

    let mut filters = HashMap::new();
    filters.insert("status".to_string(), vec!["running".to_string()]);

    let list_opts = ListContainersOptionsBuilder::default().filters(&filters).build();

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
        let Some(id) = &container.id else {
            continue;
        };

        match collect_one(docker, id).await {
            Some(m) => metrics.push(m),
            None => {
                tracing::warn!(container_id = id, "failed to collect stats for container");
            }
        }
    }

    tracing::info!(collected = metrics.len(), "finished collecting container metrics");
    metrics
}

/// Collect metrics for a single container from two samples Docker takes
/// about a second apart. `cpu_percent` is the CPU in use between them, and
/// `0.0` where Docker gives no earlier sample to measure against.
#[instrument(skip(docker), fields(container_id))]
pub async fn collect_one(docker: &bollard::Docker, container_id: &str) -> Option<ContainerMetrics> {
    let stats_opts = StatsOptionsBuilder::default().stream(false).build();

    let mut stats_stream = docker.stats(container_id, Some(stats_opts));

    let stats_response = stats_stream.next().await?.ok()?;

    parse_stats(&stats_response)
}

/// Parse a Docker stats response into our `ContainerMetrics` struct.
#[allow(clippy::similar_names)]
fn parse_stats(stats: &ContainerStatsResponse) -> Option<ContainerMetrics> {
    let container_id = stats.id.as_deref()?.to_string();
    let name = stats.name.as_deref().unwrap_or("").trim_start_matches('/').to_string();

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

#[allow(clippy::cast_precision_loss)]
fn calculate_cpu_percent(stats: &ContainerStatsResponse) -> f64 {
    let Some(cpu) = &stats.cpu_stats else {
        return 0.0;
    };
    let Some(cpu_usage) = &cpu.cpu_usage else {
        return 0.0;
    };
    let Some(precpu) = &stats.precpu_stats else {
        return 0.0;
    };

    let total_usage = cpu_usage.total_usage.unwrap_or(0) as f64;
    let system_usage = cpu.system_cpu_usage.unwrap_or(0) as f64;
    let online_cpus = f64::from(cpu.online_cpus.unwrap_or(1));

    let pre_total = precpu.cpu_usage.as_ref().and_then(|u| u.total_usage).unwrap_or(0) as f64;
    let pre_system = precpu.system_cpu_usage.unwrap_or(0) as f64;

    let cpu_delta = total_usage - pre_total;
    let system_delta = system_usage - pre_system;

    if system_delta > 0.0 && cpu_delta > 0.0 {
        return (cpu_delta / system_delta) * online_cpus * 100.0;
    }

    0.0
}

/// Extract memory usage and limit from stats.
fn extract_memory(stats: &ContainerStatsResponse) -> (u64, u64) {
    stats.memory_stats.as_ref().map_or((0, 0), |mem| {
        let usage = mem.usage.unwrap_or(0);
        // On cgroups v2, `usage` includes cache. Try to subtract it.
        let cache = mem
            .stats
            .as_ref()
            .and_then(|s| s.get("inactive_file"))
            .copied()
            .or_else(|| mem.stats.as_ref().and_then(|s| s.get("cache")).copied())
            .unwrap_or(0);

        let used = usage.saturating_sub(cache);
        let limit = mem.limit.unwrap_or(0);

        (used, limit)
    })
}

/// Aggregate network I/O across all interfaces.
fn aggregate_network(stats: &ContainerStatsResponse) -> (u64, u64) {
    stats.networks.as_ref().map_or((0, 0), |networks| {
        networks.values().fold((0u64, 0u64), |(rx, tx), iface| {
            (rx + iface.rx_bytes.unwrap_or(0), tx + iface.tx_bytes.unwrap_or(0))
        })
    })
}

/// The host the panel runs on, as one `sysinfo::System` kept between its
/// readings (OBS-024).
///
/// A `System` built for one reading answers the average since boot: with no
/// earlier sample to subtract, sysinfo divides the work of the whole uptime
/// by the whole uptime. Every reading after the first is the work between
/// the sample before and the one taken now, and sysinfo takes no new sample
/// unless more than [`sysinfo::MINIMUM_CPU_UPDATE_INTERVAL`] has passed since
/// the last. So one is kept, as the `Sampler` of the agent keeps one, and a
/// reading that comes sooner waits for the rest of the interval.
pub struct HostSampler {
    sys: sysinfo::System,
    /// When the sample `sys` holds was taken.
    sampled_at: Instant,
}

impl Default for HostSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for HostSampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostSampler")
            .field("sampled_ago_ms", &self.sampled_at.elapsed().as_millis())
            .finish()
    }
}

impl HostSampler {
    /// A sampler that has taken its first sample now, which the first
    /// reading is measured from.
    #[must_use]
    pub fn new() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_cpu_usage();
        Self { sys, sampled_at: Instant::now() }
    }

    /// Read the host.
    ///
    /// `cpu_percent` is the CPU in use between the sample before and one
    /// taken now. Where less than [`sysinfo::MINIMUM_CPU_UPDATE_INTERVAL`]
    /// has passed since that sample, this waits for the rest of it.
    #[instrument]
    pub async fn read(&mut self) -> HostMetrics {
        let cpu_percent = self.cpu_usage().await;
        self.sys.refresh_memory();

        let disks = sysinfo::Disks::new_with_refreshed_list();
        let (disk_total_bytes, disk_used_bytes) =
            disks.list().iter().fold((0u64, 0u64), |(total, used), disk| {
                let t = disk.total_space();
                let a = disk.available_space();
                (total + t, used + t.saturating_sub(a))
            });

        HostMetrics {
            cpu_percent,
            memory_total_bytes: self.sys.total_memory(),
            memory_used_bytes: self.sys.used_memory(),
            disk_total_bytes,
            disk_used_bytes,
            uptime_secs: sysinfo::System::uptime(),
        }
    }

    /// The CPU in use, in percent, from a sample taken now and the one before.
    async fn cpu_usage(&mut self) -> f64 {
        // sysinfo takes a sample only once more than the interval has passed
        // since the last one, and a reading that comes sooner than that gets
        // the reading before.
        while self.sampled_at.elapsed() <= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
            let left =
                sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(self.sampled_at.elapsed());
            tokio::time::sleep(left + Duration::from_millis(1)).await;
        }
        self.sys.refresh_cpu_usage();
        self.sampled_at = Instant::now();
        f64::from(self.sys.global_cpu_usage())
    }
}

/// The one [`HostSampler`] of the panel. `GET /monitoring/host`, the
/// threshold check and the fleet all read it, each from the sample the last
/// of them took.
///
/// A reader holds the mutex until it has taken its sample, so that the next
/// one measures from that sample. A reader dropped while it waits changes
/// nothing: the sample it would have measured from stays for the next one.
static HOST: OnceLock<AsyncMutex<HostSampler>> = OnceLock::new();

/// The sampler of the host the panel runs on: one for the whole process.
#[must_use]
pub fn host_sampler() -> &'static AsyncMutex<HostSampler> {
    HOST.get_or_init(|| AsyncMutex::new(HostSampler::new()))
}

/// Collect host-level system metrics from the [`HostSampler`] of the panel,
/// whose CPU usage is read from two samples and not averaged since boot.
///
/// # Errors
///
/// This function currently never fails, but returns a `MonitorResult` for
/// forward compatibility with future sysinfo integration that might fail.
#[instrument]
pub async fn collect_host() -> MonitorResult<HostMetrics> {
    Ok(host_sampler().lock().await.read().await)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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
        assert_eq!(cpu, 0.0);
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

    #[tokio::test]
    async fn test_collect_host_returns_struct() {
        let result = collect_host().await;
        assert!(result.is_ok());
        let host = result.unwrap();
        // Just verify the struct is populated; exact values depend on host.
        assert_ne!(format!("{host:?}"), "");
    }
    #[tokio::test]
    async fn collect_host_rises_under_a_load_and_falls_after_it() {
        // One attempt can land on a host another process is loading; the
        // reading is what it is, so a miss is retried rather than trusted.
        for _attempt in 0..3 {
            let idle_before = collect_host().await.expect("host metrics");
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let threads =
                std::thread::available_parallelism().map_or(2, |count| count.get().min(8));
            let mut handles = Vec::new();
            for _ in 0..threads {
                let stop = std::sync::Arc::clone(&stop);
                handles.push(std::thread::spawn(move || {
                    let mut value = 0_u64;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        value = value.wrapping_add(1);
                    }
                    std::hint::black_box(value);
                }));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            let loaded = collect_host().await.expect("host metrics under load");
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            for handle in handles {
                let _ = handle.join();
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            let idle_after = collect_host().await.expect("host metrics after load");
            let lowest_idle = idle_before.cpu_percent.min(idle_after.cpu_percent);
            if loaded.cpu_percent > lowest_idle + 15.0 && loaded.cpu_percent >= 40.0 {
                return;
            }
        }
        panic!("the host CPU did not rise under a load and fall after it in three attempts");
    }
}
