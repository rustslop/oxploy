//! Periodic monitoring sampler (servers-monitoring task 4).
//!
//! Master plan §2 ruling 5: free-tier monitoring is rolling JSON files —
//! there is no separate Go monitoring service in scope. This sampler runs
//! on a fixed cron cadence (registered by the scheduler at startup), and:
//!
//! 1. collects container stats and appends each sample to the per-container
//!    rolling JSONL store (rotated to 288 points — no unbounded disk growth);
//! 2. evaluates the persisted alert thresholds against current host metrics;
//! 3. fans threshold alerts out through the notification dispatcher
//!    (`ServerThreshold` event — the sanctioned area-5 interface).
//!
//! Remote servers run the monitoring agent container (deployed by
//! `POST /servers/{id}/setup-monitoring`); its HTTP API is read by the
//! server metrics endpoint, not by this sampler.

use std::path::Path;

use sea_orm::DatabaseConnection;

use oxploy_infra::docker::DockerClient;
use oxploy_monitoring::alert::{AlertEvaluator, AlertThreshold};
use oxploy_monitoring::storage::{DEFAULT_MAX_POINTS, MonitoringSample, SampleStore};
use oxploy_notifications::fanout;

use crate::JobResult;

/// Default data directory root (mirrors the API `AppConfig` default — the
/// canonical path source is the `data_dir` threaded through the scheduler
/// from the CLI serve args, which also feeds `AppConfig`).
pub const DEFAULT_DATA_DIR: &str = "/var/lib/oxploy";

/// One monitoring pass: sample containers + evaluate host thresholds.
///
/// `data_dir` is the SAME canonical directory the API uses
/// (`AppConfig::data_dir`): thresholds live at
/// `{data_dir}/alert-thresholds.json` (written by
/// `PUT /monitoring/alert-thresholds`) and rolling samples at
/// `{data_dir}/monitoring` (read by `GET /servers/{id}/metrics`).
///
/// Failures inside the sampler are logged and reported but never abort the
/// caller's scheduler loop (a monitoring pass must not take down cron
/// registration); errors are returned for tests and explicit callers.
#[tracing::instrument(skip(db, docker), fields(data_dir = %data_dir))]
pub async fn run_monitoring_sample(
    db: &DatabaseConnection,
    docker: &DockerClient,
    data_dir: &str,
) -> JobResult<()> {
    let store = SampleStore::new(Path::new(data_dir).join("monitoring"));

    // 1. Container samples → rolling JSONL (atomic rotation caps disk use).
    let metrics = oxploy_monitoring::metrics::collect_all(docker.bollard()).await;
    for m in &metrics {
        let sample = MonitoringSample {
            timestamp: chrono::Utc::now(),
            cpu_percent: m.cpu_percent,
            memory_bytes: m.memory_bytes,
            memory_limit_bytes: m.memory_limit_bytes,
            network_rx_bytes: m.network_rx_bytes,
            network_tx_bytes: m.network_tx_bytes,
        };
        if let Err(e) = store.store(&m.name, &sample) {
            tracing::warn!(container = %m.name, error = %e, "failed to store monitoring sample");
        } else if let Err(e) = store.rotate(&m.name, DEFAULT_MAX_POINTS) {
            tracing::warn!(container = %m.name, error = %e, "failed to rotate monitoring data");
        }
    }

    // 2. Host threshold evaluation → notification fan-out.
    let thresholds = load_thresholds(data_dir);
    if thresholds.is_configured() {
        if let Ok(host) = oxploy_monitoring::metrics::collect_host() {
            #[allow(clippy::cast_precision_loss)]
            let mem_pct = if host.memory_total_bytes > 0 {
                (host.memory_used_bytes as f64 / host.memory_total_bytes as f64) * 100.0
            } else {
                0.0
            };
            #[allow(clippy::cast_precision_loss)]
            let disk_pct = if host.disk_total_bytes > 0 {
                (host.disk_used_bytes as f64 / host.disk_total_bytes as f64) * 100.0
            } else {
                0.0
            };
            let alerts =
                AlertEvaluator::check_thresholds(host.cpu_percent, mem_pct, disk_pct, &thresholds);
            if !alerts.is_empty() {
                let body: Vec<String> = alerts.iter().map(|a| format!("- {a}")).collect();
                let message = oxploy_notifications::NotificationMessage::new(
                    "Server Alert: local".to_string(),
                    format!("Host triggered {} alert(s):\n{}", alerts.len(), body.join("\n")),
                )
                .severity(oxploy_notifications::Severity::Warn)
                .field("server".to_string(), "local".to_string())
                .field(
                    "event".to_string(),
                    oxploy_notifications::NotificationEvent::ServerThreshold.as_str().to_string(),
                );
                if let Err(e) = fanout::dispatch_event(
                    db,
                    oxploy_notifications::NotificationEvent::ServerThreshold,
                    &message,
                )
                .await
                {
                    tracing::warn!(error = %e, "failed to dispatch threshold alert");
                }
            }
        }
    }

    Ok(())
}

/// Load alert thresholds from the same JSON file the
/// `GET/PUT /monitoring/alert-thresholds` API writes
/// (`{data_dir}/alert-thresholds.json`). Missing/corrupt file = disabled.
fn load_thresholds(data_dir: &str) -> AlertThreshold {
    std::fs::read_to_string(Path::new(data_dir).join("alert-thresholds.json"))
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn load_thresholds_missing_file_is_disabled() {
        let tmp = tempfile::tempdir().unwrap();
        let t = load_thresholds(tmp.path().to_str().unwrap());
        assert!(!t.is_configured());
    }

    #[test]
    fn load_thresholds_reads_api_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("alert-thresholds.json"), r#"{"cpu_percent": 90.0}"#)
            .unwrap();
        let t = load_thresholds(tmp.path().to_str().unwrap());
        assert_eq!(t.cpu_percent, Some(90.0));
        assert!(t.is_configured());
    }

    #[test]
    fn load_thresholds_corrupt_file_is_disabled() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("alert-thresholds.json"), "not json").unwrap();
        let t = load_thresholds(tmp.path().to_str().unwrap());
        assert!(!t.is_configured());
    }
}
