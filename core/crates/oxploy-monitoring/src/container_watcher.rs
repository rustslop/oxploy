//! Container event watcher for real-time status updates.

use std::collections::HashMap;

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
pub struct ContainerWatcher {
    /// Current container states.
    states: HashMap<String, String>,
}

impl ContainerWatcher {
    /// Create a new watcher.
    pub fn new() -> Self {
        Self {
            states: HashMap::new(),
        }
    }

    /// Start watching container events.
    pub async fn start(&mut self, _docker: &bollard::Docker) {
        // TODO: Subscribe to bollard events stream
    }

    /// Get current state for a container.
    pub fn get_state(&self, container_id: &str) -> Option<&str> {
        self.states.get(container_id).map(|s| s.as_str())
    }
}

impl std::fmt::Debug for ContainerWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerWatcher")
            .field("container_count", &self.states.len())
            .finish()
    }
}
