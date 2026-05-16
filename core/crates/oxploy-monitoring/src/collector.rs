//! Background monitoring collection loop.
//!
//! Periodically collects Docker container metrics and host metrics,
//! persists samples to the JSONL store, rotates old data, and
//! evaluates alert thresholds for notification dispatch.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — periodic monitoring task.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;
use tokio::time::{Duration, interval};
use tracing::{info, warn};

use crate::alert::{AlertThreshold, evaluate_and_dispatch};
use crate::metrics;
use crate::storage::{DEFAULT_MAX_POINTS, MonitoringSample, SampleStore};

/// Configuration for the background monitoring collector.
#[derive(Debug, Clone)]
pub struct CollectorConfig {
    /// Base directory for monitoring data storage.
    pub data_dir: PathBuf,
    /// Collection interval in seconds (default: 300 = 5 minutes).
    pub interval_secs: u64,
    /// Maximum data points per app before rotation (default: 288 = 24h at 5min).
    pub max_points: usize,
    /// Alert thresholds. If not configured, alerts are skipped.
    pub alert_thresholds: AlertThreshold,
    /// Server name for alert messages.
    pub server_name: String,
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from("/etc/oxploy/monitoring"),
            interval_secs: 300,
            max_points: DEFAULT_MAX_POINTS,
            alert_thresholds: AlertThreshold::default(),
            server_name: "local".to_string(),
        }
    }
}

/// Start the background monitoring collection loop.
///
/// Spawns a `tokio` task that:
/// 1. Collects container metrics via the Docker API
/// 2. Persists each sample to the JSONL store
/// 3. Rotates old data points exceeding `max_points`
/// 4. Evaluates alert thresholds and dispatches notifications
///
/// Returns a `tokio::task::JoinHandle` that can be aborted to stop collection.
pub fn start_collection_loop(
    docker: bollard::Docker,
    config: CollectorConfig,
    notification_dispatcher: Option<Arc<oxploy_notifications::NotificationDispatcher>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(collection_loop(docker, config, notification_dispatcher))
}

async fn collection_loop(
    docker: bollard::Docker,
    config: CollectorConfig,
    notification_dispatcher: Option<Arc<oxploy_notifications::NotificationDispatcher>>,
) {
    let store = SampleStore::new(config.data_dir.clone());
    let mut ticker = interval(Duration::from_secs(config.interval_secs));

    info!(
        interval_secs = config.interval_secs,
        max_points = config.max_points,
        "monitoring collection loop started"
    );

    // First tick completes immediately.
    ticker.tick().await;

    loop {
        ticker.tick().await;

        if let Err(e) = collect_and_persist(&docker, &store, &config).await {
            warn!(error = %e, "monitoring collection cycle failed");
        }

        // Evaluate alert thresholds and dispatch notifications.
        if config.alert_thresholds.is_configured() {
            if let Some(ref dispatcher) = notification_dispatcher {
                if let Err(e) =
                    evaluate_and_dispatch(&config.alert_thresholds, &config.server_name, dispatcher)
                        .await
                {
                    warn!(error = %e, "alert evaluation failed");
                }
            }
        }
    }
}

/// Run one collection cycle: gather container metrics, persist, rotate.
async fn collect_and_persist(
    docker: &bollard::Docker,
    store: &SampleStore,
    config: &CollectorConfig,
) -> Result<(), crate::MonitorError> {
    let container_metrics = metrics::collect_all(docker).await;
    let now = Utc::now();

    let mut app_names = Vec::new();

    for cm in &container_metrics {
        let sample = MonitoringSample {
            timestamp: now,
            cpu_percent: cm.cpu_percent,
            memory_bytes: cm.memory_bytes,
            memory_limit_bytes: cm.memory_limit_bytes,
            network_rx_bytes: cm.network_rx_bytes,
            network_tx_bytes: cm.network_tx_bytes,
        };

        if let Err(e) = store.store(&cm.name, &sample) {
            warn!(app = %cm.name, error = %e, "failed to store monitoring sample");
        } else {
            app_names.push(cm.name.clone());
        }
    }

    // Rotate all collected apps.
    for app_name in &app_names {
        if let Err(e) = store.rotate(app_name, config.max_points) {
            warn!(app = %app_name, error = %e, "failed to rotate monitoring data");
        }
    }

    // Also collect and store host metrics.
    match metrics::collect_host() {
        Ok(host) => {
            let host_sample = MonitoringSample {
                timestamp: now,
                cpu_percent: host.cpu_percent,
                memory_bytes: host.memory_used_bytes,
                memory_limit_bytes: host.memory_total_bytes,
                network_rx_bytes: 0,
                network_tx_bytes: 0,
            };
            if let Err(e) = store.store("__host__", &host_sample) {
                warn!(error = %e, "failed to store host monitoring sample");
            }
            if let Err(e) = store.rotate("__host__", config.max_points) {
                warn!(error = %e, "failed to rotate host monitoring data");
            }
        }
        Err(e) => {
            warn!(error = %e, "failed to collect host metrics");
        }
    }

    info!(containers = app_names.len(), "monitoring collection cycle complete");

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn collector_config_default() {
        let config = CollectorConfig::default();
        assert_eq!(config.interval_secs, 300);
        assert_eq!(config.max_points, 288);
        assert!(!config.alert_thresholds.is_configured());
        assert_eq!(config.server_name, "local");
    }

    #[test]
    fn collector_config_custom() {
        let config = CollectorConfig {
            data_dir: PathBuf::from("/tmp/monitoring"),
            interval_secs: 60,
            max_points: 100,
            alert_thresholds: AlertThreshold::new().with_cpu(90.0),
            server_name: "prod-1".to_string(),
        };
        assert_eq!(config.interval_secs, 60);
        assert_eq!(config.max_points, 100);
        assert!(config.alert_thresholds.is_configured());
        assert_eq!(config.server_name, "prod-1");
    }

    #[test]
    fn collector_config_store_path() {
        let config = CollectorConfig {
            data_dir: PathBuf::from("/var/lib/oxploy/monitoring"),
            ..Default::default()
        };
        let store = SampleStore::new(config.data_dir.clone());
        assert_eq!(store.base_dir(), &config.data_dir);
    }
}
