//! Job scheduler using tokio intervals.

#![allow(clippy::unused_async)]

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// A scheduled recurring job.
struct ScheduledJob {
    /// Cron expression.
    cron: String,
    /// The running task handle.
    handle: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for ScheduledJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScheduledJob")
            .field("cron", &self.cron)
            .finish_non_exhaustive()
    }
}

/// Job scheduler that manages recurring background tasks.
#[derive(Debug, Default)]
pub struct JobScheduler {
    jobs: Arc<RwLock<HashMap<String, ScheduledJob>>>,
}

impl JobScheduler {
    /// Create a new scheduler.
    pub fn new() -> Self {
        Self::default()
    }

    /// Start all scheduled jobs.
    pub async fn start(&self) {
        // TODO: Load schedules from DB, spawn tokio tasks for each
    }

    /// Stop all scheduled jobs.
    pub async fn stop(&self) {
        let mut jobs = self.jobs.write().await;
        for (_, job) in jobs.drain() {
            job.handle.abort();
        }
    }
}
