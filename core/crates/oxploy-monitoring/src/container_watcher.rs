//! Container event watcher for real-time status updates.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — Docker event subscription.

use std::collections::HashMap;
use std::sync::Arc;

use bollard::models::EventMessageTypeEnum;
use bollard::query_parameters::EventsOptionsBuilder;
use futures::StreamExt;
use tokio::sync::RwLock;
use tracing::{info, instrument, warn};

/// Container state change event.
#[derive(Debug, Clone)]
pub struct ContainerEvent {
    /// Container ID.
    pub container_id: String,
    /// Container name.
    pub name: String,
    /// New status.
    pub status: String,
    /// Timestamp.
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// Watches Docker container events and maintains a live state map.
///
/// This struct is `Send + Sync` safe: the internal state map is protected
/// by a `tokio::sync::RwLock`, and the event loop runs on a background
/// `tokio::task`.
pub struct ContainerWatcher {
    /// Current container states, keyed by container ID.
    states: Arc<RwLock<HashMap<String, String>>>,
}

impl ContainerWatcher {
    /// Create a new watcher.
    #[must_use]
    pub fn new() -> Self {
        Self {
            states: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Start watching container events in a background task.
    ///
    /// Subscribes to the Docker events stream and filters for container
    /// lifecycle events: `start`, `stop`, `die`, `destroy`, `pause`,
    /// `unpause`, `rename`, `health_status`, `restart`, `kill`, `oom`.
    ///
    /// The spawned task runs until the Docker event stream ends or errors.
    /// The `Docker` handle is cloned internally for use by the spawned task.
    #[instrument(skip(docker))]
    pub fn start(&self, docker: &bollard::Docker) {
        let docker = docker.clone();
        let states = Arc::clone(&self.states);

        tokio::spawn(async move {
            let mut filters = HashMap::new();
            filters.insert("type".to_string(), vec!["container".to_string()]);

            let event_opts = EventsOptionsBuilder::default()
                .filters(&filters)
                .build();

            let mut event_stream = docker.events(Some(event_opts));

            info!("container watcher: subscribed to Docker events");

            while let Some(event_result) = event_stream.next().await {
                match event_result {
                    Ok(event) => {
                        if event.typ != Some(EventMessageTypeEnum::CONTAINER) {
                            continue;
                        }

                        let container_id = match &event.actor {
                            Some(actor) => match &actor.id {
                                Some(id) => id.clone(),
                                None => continue,
                            },
                            None => continue,
                        };

                        let action = match &event.action {
                            Some(a) => a.clone(),
                            None => continue,
                        };

                        // Only track relevant container events.
                        match action.as_str() {
                            "start"
                            | "stop"
                            | "die"
                            | "destroy"
                            | "pause"
                            | "unpause"
                            | "rename"
                            | "health_status"
                            | "restart"
                            | "kill"
                            | "oom" => {
                                let name = event
                                    .actor
                                    .as_ref()
                                    .and_then(|a| a.attributes.as_ref())
                                    .and_then(|attrs| attrs.get("name"))
                                    .cloned()
                                    .unwrap_or_default();

                                info!(
                                    container_id = %container_id,
                                    action = %action,
                                    name = %name,
                                    "container state changed"
                                );

                                let mut states_guard = states.write().await;
                                states_guard.insert(container_id.clone(), action.clone());
                            }
                            _ => {
                                // Ignore other events (exec, attach, top, etc.)
                            }
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "container watcher: error reading Docker event stream");
                        // Break out of the loop on stream error; the watcher stops.
                        break;
                    }
                }
            }

            warn!("container watcher: event stream ended");
        });
    }

    /// Get current state for a container.
    #[must_use]
    pub async fn get_state(&self, container_id: &str) -> Option<String> {
        let states = self.states.read().await;
        states.get(container_id).cloned()
    }

    /// Get a snapshot of all container states.
    pub async fn get_all_states(&self) -> HashMap<String, String> {
        let states = self.states.read().await;
        states.clone()
    }
}

impl Default for ContainerWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ContainerWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // We cannot hold the async lock in a sync Debug impl,
        // so just show a placeholder.
        f.debug_struct("ContainerWatcher")
            .field("states", &"<RwLock<HashMap>>")
            .finish()
    }
}

// Safety: ContainerWatcher is Send + Sync because:
// - Arc<RwLock<HashMap<String, String>>> is Send + Sync.
// - tokio::sync::RwLock<T> is Send + Sync when T: Send + Sync.
// - HashMap<String, String> is Send + Sync.

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_watcher_default_and_new() {
        let watcher = ContainerWatcher::new();
        let default_watcher = ContainerWatcher::default();
        // Both create equivalent instances; verify Debug formatting works.
        let _ = format!("{watcher:?}");
        let _ = format!("{default_watcher:?}");
    }

    #[tokio::test]
    async fn test_get_all_states_empty() {
        let watcher = ContainerWatcher::new();
        let states = watcher.get_all_states().await;
        assert!(states.is_empty());
    }

    #[tokio::test]
    async fn test_get_state_missing() {
        let watcher = ContainerWatcher::new();
        let state = watcher.get_state("nonexistent").await;
        assert!(state.is_none());
    }
}
