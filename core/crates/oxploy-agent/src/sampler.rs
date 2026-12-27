//! Reading the host and its containers.
//!
//! A Docker container inside an LXC guest sees the physical host in its own `/proc`, so the
//! files of the server are mounted under `/host` and read from there. The containers are
//! read through the daemon's socket. Docker takes about a second to read a
//! container, since it measures the CPU over an interval rather than over
//! the life of the container, so containers are read a number at a time.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bollard::Docker;
use bollard::models::ContainerStatsResponse;
use bollard::query_parameters::{ListContainersOptionsBuilder, StatsOptionsBuilder};
use futures_util::{StreamExt, stream};
use oxploy_domain::agent::{ContainerReading, HostSample, Tick};
use sysinfo::System;
use tracing::{debug, warn};

use crate::guest::Guest;

/// How many containers are read at once.
const CONCURRENCY: usize = 16;

/// How long the reading of one container may take before it is given up.
const STAT_TIMEOUT: Duration = Duration::from_secs(10);

/// How many characters of a container's id a reading names it by, as Docker
/// names a container in `docker ps`.
const SHORT_ID_CHARS: usize = 12;

/// Reads the host and its containers.
pub struct Sampler {
    docker: Docker,
    sys: System,
    guest: Guest,
}

impl Sampler {
    /// A sampler reading through `docker`.
    ///
    /// The CPU usage is the change since the reading before, so one is taken
    /// now to measure the first tick against.
    pub fn new(docker: Docker) -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        Self { docker, sys, guest: Guest::mounted() }
    }

    /// Read the host and every container that runs.
    pub async fn read(&mut self) -> Tick {
        let timestamp = now_millis();
        let host = self.read_host(timestamp);
        let containers = self.read_containers(timestamp).await;
        debug!(containers = containers.len(), "read the host and its containers");
        Tick { host, containers }
    }

    fn read_host(&mut self, timestamp: i64) -> HostSample {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let (disk_total_bytes, disk_used_bytes) = root_disk(&disks).unwrap_or((0, 0));
        let load = System::load_average();
        let mut sample = HostSample {
            timestamp,
            cpu_percent: f64::from(self.sys.global_cpu_usage()),
            cpu_count: u32::try_from(self.sys.cpus().len()).unwrap_or(u32::MAX),
            memory_total_bytes: self.sys.total_memory(),
            memory_used_bytes: self.sys.used_memory(),
            disk_total_bytes,
            disk_used_bytes,
            uptime_secs: System::uptime(),
            load_1: load.one,
            load_5: load.five,
            load_15: load.fifteen,
        };
        self.guest.correct(&mut sample);
        sample
    }

    async fn read_containers(&self, timestamp: i64) -> Vec<ContainerReading> {
        let mut filters = HashMap::new();
        filters.insert("status".to_owned(), vec!["running".to_owned()]);
        let options = ListContainersOptionsBuilder::default().filters(&filters).build();
        let listed = match self.docker.list_containers(Some(options)).await {
            Ok(listed) => listed,
            Err(e) => {
                warn!(error = %e, "the containers could not be listed; this tick reads the host only");
                return Vec::new();
            }
        };
        let docker = self.docker.clone();
        stream::iter(listed)
            .filter_map(|container| async move { container.id })
            .map(|id| {
                let docker = docker.clone();
                async move {
                    tokio::time::timeout(STAT_TIMEOUT, read_one(&docker, &id, timestamp))
                        .await
                        .unwrap_or_else(|_| {
                            warn!(container = %id, "the container could not be read in time; it is left out of this tick");
                            None
                        })
                }
            })
            .buffer_unordered(CONCURRENCY)
            .filter_map(|reading| async move { reading })
            .collect()
            .await
    }
}

/// The reading of one container, or `None` where Docker gives none.
async fn read_one(docker: &Docker, id: &str, timestamp: i64) -> Option<ContainerReading> {
    // Not one-shot: that measures the CPU over the life of the container,
    // where the reading of two samples measures it over the second before.
    let options = StatsOptionsBuilder::default().stream(false).build();
    let stats = docker.stats(id, Some(options)).next().await?.ok()?;
    let (memory_bytes, memory_limit_bytes) = memory_of(&stats);
    Some(ContainerReading {
        timestamp,
        id: id.chars().take(SHORT_ID_CHARS).collect(),
        name: stats.name.as_deref().unwrap_or_default().trim_start_matches('/').to_owned(),
        cpu_percent: cpu_percent_of(&stats),
        memory_bytes,
        memory_limit_bytes,
        network_rx_bytes: network_of(&stats).0,
        network_tx_bytes: network_of(&stats).1,
    })
}

/// CPU in use where `100.0` is one core busy, from the change between the
/// sample before and this one; `0.0` where there is no change to measure.
#[allow(clippy::cast_precision_loss)] // nanoseconds of CPU as a ratio: the fraction of a nanosecond is nothing to keep
fn cpu_percent_of(stats: &ContainerStatsResponse) -> f64 {
    let Some(cpu) = &stats.cpu_stats else {
        return 0.0;
    };
    let (Some(usage), Some(before)) = (&cpu.cpu_usage, &stats.precpu_stats) else {
        return 0.0;
    };
    let cpu_delta = usage
        .total_usage
        .unwrap_or(0)
        .saturating_sub(before.cpu_usage.as_ref().and_then(|u| u.total_usage).unwrap_or(0));
    let system_delta =
        cpu.system_cpu_usage.unwrap_or(0).saturating_sub(before.system_cpu_usage.unwrap_or(0));
    if cpu_delta == 0 || system_delta == 0 {
        return 0.0;
    }
    (cpu_delta as f64 / system_delta as f64)
        * f64::from(cpu.online_cpus.unwrap_or(1).max(1))
        * 100.0
}

/// Memory in use, without the page cache the container's processes fill, and
/// the memory the container may use at most.
fn memory_of(stats: &ContainerStatsResponse) -> (u64, u64) {
    stats.memory_stats.as_ref().map_or((0, 0), |mem| {
        let cache = mem
            .stats
            .as_ref()
            .and_then(|s| s.get("inactive_file"))
            .or_else(|| mem.stats.as_ref().and_then(|s| s.get("cache")))
            .copied()
            .unwrap_or(0);
        (mem.usage.unwrap_or(0).saturating_sub(cache), mem.limit.unwrap_or(0))
    })
}

/// Bytes received and sent over the interfaces of the container.
fn network_of(stats: &ContainerStatsResponse) -> (u64, u64) {
    stats.networks.as_ref().map_or((0, 0), |networks| {
        networks.values().fold((0, 0), |(rx, tx), iface| {
            (
                rx.saturating_add(iface.rx_bytes.unwrap_or(0)),
                tx.saturating_add(iface.tx_bytes.unwrap_or(0)),
            )
        })
    })
}

/// Space and space in use of the filesystem holding `/` of the host: the
/// last of the mounts on `/`, which is the one a read of `/` reaches.
fn root_disk(disks: &sysinfo::Disks) -> Option<(u64, u64)> {
    let root = disks.list().iter().rev().find(|disk| disk.mount_point() == Path::new("/"))?;
    Some((root.total_space(), root.total_space().saturating_sub(root.available_space())))
}

fn now_millis() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis()))
        .unwrap_or(i64::MAX)
}
