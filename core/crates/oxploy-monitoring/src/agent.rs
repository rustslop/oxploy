//! What the agents pushed (OBS-006): the panel's memory of the readings of
//! each server that has an agent.
//!
//! An agent posts ticks to `POST /api/v1/agent/metrics`; [`AgentMetrics`]
//! keeps, for each server, the last readings of its host and the latest
//! reading of each of its containers. It lives in the memory of the panel
//! and goes when the panel restarts, to be filled again by the next tick;
//! the history of the containers that survives that is
//! [`crate::history::ContainerHistory`], on disk.
//! A tick the panel has already is not kept twice, so an agent that cannot
//! tell whether its last batch arrived may send it again.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};

use oxploy_domain::agent::{ContainerReading, HostSample, Ingested, Tick};

/// How many readings of the host are kept for one server: two hours at the
/// interval an agent is installed with by default.
pub const HOST_HISTORY: usize = 720;

/// What the panel keeps of one server.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerReadings {
    /// The server.
    pub server_id: String,
    /// Version the agent named in its last batch.
    pub agent_version: String,
    /// When the panel last took a batch of the agent, in milliseconds since
    /// the epoch.
    pub last_push_at: i64,
    /// Readings of the host, oldest first, the last [`HOST_HISTORY`].
    pub host: VecDeque<HostSample>,
    /// The latest reading of each container, by the short id Docker knows it
    /// by.
    pub containers: BTreeMap<String, ContainerReading>,
}

impl ServerReadings {
    /// The latest reading of the host.
    #[must_use]
    pub fn latest_host(&self) -> Option<&HostSample> {
        self.host.back()
    }

    /// The latest reading of each container, by name.
    #[must_use]
    pub fn containers_by_name(&self) -> Vec<&ContainerReading> {
        let mut readings: Vec<_> = self.containers.values().collect();
        readings.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        readings
    }

    /// Take `ticks` of the agent `version`, and count what it kept and what
    /// it had already: a reading of a moment a series has is kept once.
    fn take(&mut self, version: &str, ticks: &[Tick]) -> Ingested {
        let mut taken = Ingested { host: 0, containers: 0, duplicates: 0 };
        for tick in ticks {
            let at = tick.host.timestamp;
            if let Some(kept) = self.host.iter_mut().find(|sample| sample.timestamp == at) {
                *kept = tick.host;
            } else {
                self.host.push_back(tick.host);
                if self.host.len() > HOST_HISTORY {
                    self.host.pop_front();
                }
                taken.host += 1;
            }
            for reading in &tick.containers {
                match self.containers.get_mut(&reading.id) {
                    Some(kept) if kept.timestamp >= reading.timestamp => {}
                    Some(kept) => {
                        *kept = reading.clone();
                        taken.containers += 1;
                    }
                    None => {
                        taken.containers += 1;
                        self.containers.insert(reading.id.clone(), reading.clone());
                    }
                }
            }
        }
        version.clone_into(&mut self.agent_version);
        self.last_push_at = chrono::Utc::now().timestamp_millis();
        taken.duplicates =
            ticks.iter().map(readings_of).sum::<usize>() - taken.host - taken.containers;
        taken
    }
}

/// How many readings a tick holds: one of the host and one per container.
fn readings_of(tick: &Tick) -> usize {
    1 + tick.containers.len()
}

/// What every agent pushed, by server.
///
/// It is one map behind a mutex: the lock is never held across an `await`.
#[derive(Debug, Default)]
pub struct AgentMetrics {
    servers: Mutex<HashMap<String, ServerReadings>>,
}

impl AgentMetrics {
    /// Take the `ticks` the agent `version` of `server_id` pushed.
    pub fn ingest(&self, server_id: &str, version: &str, ticks: &[Tick]) -> Ingested {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        servers
            .entry(server_id.to_owned())
            .or_insert_with(|| ServerReadings {
                server_id: server_id.to_owned(),
                agent_version: String::new(),
                last_push_at: 0,
                host: VecDeque::new(),
                containers: BTreeMap::new(),
            })
            .take(version, ticks)
    }

    /// What is kept of `server_id`, or `None` where no agent of it has
    /// pushed since the panel started.
    #[must_use]
    pub fn server(&self, server_id: &str) -> Option<ServerReadings> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner).get(server_id).cloned()
    }

    /// What is kept of every server, by id.
    #[must_use]
    pub fn all(&self) -> Vec<ServerReadings> {
        let mut all: Vec<_> =
            self.servers.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect();
        all.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        all
    }
}
