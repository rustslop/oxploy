//! What `oxploy-agent` pushes to the panel (OBS-006, OBS-007, OBS-008).
//!
//! The agent reads the host and its containers at a steady interval, keeps
//! every reading on its own disk until the panel has taken it, and posts the
//! readings in batches to `POST /api/v1/agent/metrics` with the token of its
//! server. These are the shapes of that exchange, shared by the agent and
//! the panel. They carry no behaviour and do no I/O.

use serde::{Deserialize, Serialize};

/// The version of this protocol a batch declares, so the panel can tell the
/// readings of an agent it no longer understands from a malformed request.
pub const PROTOCOL_VERSION: u16 = 1;

/// Seconds between two readings of an agent installed with no interval.
pub const DEFAULT_INTERVAL_SECS: u32 = 10;

/// The shortest interval an agent may be given: the panel is asked once per
/// interval per server, and Docker needs about a second to read a container.
pub const MIN_INTERVAL_SECS: u32 = 2;

/// The longest interval an agent may be given.
pub const MAX_INTERVAL_SECS: u32 = 3600;

/// The most ticks one batch carries. An agent with a backlog sends it in
/// batches of this size, each a request of its own.
pub const MAX_TICKS_PER_BATCH: usize = 500;

/// The most containers one tick may read.
pub const MAX_CONTAINERS_PER_TICK: usize = 5000;

/// The most characters of an agent version the panel keeps.
pub const MAX_VERSION_CHARS: usize = 64;

/// One reading of the host an agent runs on.
///
/// In a container the agent reads the host's `/proc`, so these are the
/// figures of the server and not of the container.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HostSample {
    /// When the host was read, in milliseconds since the epoch.
    pub timestamp: i64,
    /// CPU in use over the interval before the reading, in percent of every
    /// core taken together: `100.0` is every core busy.
    pub cpu_percent: f64,
    /// How many cores the host has.
    pub cpu_count: u32,
    /// Memory the host has.
    pub memory_total_bytes: u64,
    /// Memory in use, as the kernel counts it: without what it can drop.
    pub memory_used_bytes: u64,
    /// Space and space in use of the filesystem holding `/` of the host.
    pub disk_total_bytes: u64,
    /// Of it, the space in use.
    pub disk_used_bytes: u64,
    /// How long the host has been up.
    pub uptime_secs: u64,
    /// Load averages over one, five and fifteen minutes.
    pub load_1: f64,
    /// Over five minutes.
    pub load_5: f64,
    /// Over fifteen minutes.
    pub load_15: f64,
}

/// One reading of a container, taken at the moment of the tick that carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContainerReading {
    /// When the container was read, in milliseconds since the epoch: the
    /// moment of the tick.
    pub timestamp: i64,
    /// The first twelve characters of the container's id.
    pub id: String,
    /// The container's first name, without the slash.
    pub name: String,
    /// CPU in use, where `100.0` is one core busy: every core busy is
    /// `100.0` times the cores of the host.
    pub cpu_percent: f64,
    /// Memory in use, without the page cache the container's processes fill.
    pub memory_bytes: u64,
    /// Memory the container may use at most; the host's memory where Docker
    /// sets no limit.
    pub memory_limit_bytes: u64,
    /// Bytes received and sent over the container's interfaces since it
    /// started.
    pub network_rx_bytes: u64,
    /// Bytes sent.
    pub network_tx_bytes: u64,
}

/// Everything the agent read at one tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tick {
    /// The host.
    pub host: HostSample,
    /// Every container that was running, in the order Docker lists them.
    pub containers: Vec<ContainerReading>,
}

/// A batch of ticks, posted to the panel with the token of `server_id`.
///
/// The ticks are oldest first and carry their own timestamps, so a backlog
/// the agent kept while the panel was down arrives in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricsBatch {
    /// [`PROTOCOL_VERSION`] of this batch.
    pub protocol: u16,
    /// Version of the agent, as the panel gave its image.
    pub agent_version: String,
    /// The server the agent was installed for.
    pub server_id: String,
    /// The ticks, at most [`MAX_TICKS_PER_BATCH`].
    pub ticks: Vec<Tick>,
}

/// What the panel answers a batch it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ingested {
    /// Readings of the host it took.
    pub host: usize,
    /// Readings of containers it took.
    pub containers: usize,
    /// Readings it did not take, because it had one of the same series at the
    /// same moment already.
    pub duplicates: usize,
}
