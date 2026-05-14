//! Monitoring alert threshold evaluation and notification dispatch.
//!
//! Evaluates host metrics (CPU, memory, disk) against configurable thresholds
//! and dispatches notifications when any threshold is exceeded.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — threshold alerting logic.

use std::fmt;

use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::MonitorResult;

/// Configurable alert thresholds for host metrics.
///
/// Each field is optional; `None` means "no alert for this metric".
/// Values are percentages (0.0–100.0).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AlertThreshold {
    /// CPU usage percentage that triggers an alert (e.g. `90.0` for 90%).
    pub cpu_percent: Option<f64>,
    /// Memory usage percentage that triggers an alert.
    pub memory_percent: Option<f64>,
    /// Disk usage percentage that triggers an alert.
    pub disk_percent: Option<f64>,
}

impl AlertThreshold {
    /// Create a new threshold configuration with all fields set to `None`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the CPU alert threshold.
    pub fn with_cpu(mut self, percent: f64) -> Self {
        self.cpu_percent = Some(percent.clamp(0.0, 100.0));
        self
    }

    /// Set the memory alert threshold.
    pub fn with_memory(mut self, percent: f64) -> Self {
        self.memory_percent = Some(percent.clamp(0.0, 100.0));
        self
    }

    /// Set the disk alert threshold.
    pub fn with_disk(mut self, percent: f64) -> Self {
        self.disk_percent = Some(percent.clamp(0.0, 100.0));
        self
    }

    /// Check whether any threshold is configured.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        self.cpu_percent.is_some() || self.memory_percent.is_some() || self.disk_percent.is_some()
    }
}

/// A single triggered alert describing which metric exceeded its threshold.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    /// The metric name that exceeded the threshold (e.g. `"cpu"`, `"memory"`, `"disk"`).
    pub metric: String,
    /// Current observed value (percentage).
    pub current_value: f64,
    /// The configured threshold (percentage).
    pub threshold: f64,
    /// Human-readable message describing the alert.
    pub message: String,
}

impl fmt::Display for &Alert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} (current: {:.1}%, threshold: {:.1}%)",
            self.metric, self.message, self.current_value, self.threshold
        )
    }
}

/// Evaluates host metrics against configured alert thresholds.
#[derive(Debug)]
pub struct AlertEvaluator;

impl AlertEvaluator {
    /// Check if any threshold is exceeded and return the triggered alerts.
    ///
    /// Compares each metric's current value against the corresponding
    /// threshold. Only metrics with a configured threshold are checked.
    #[instrument(skip(thresholds))]
    pub fn check_thresholds(
        cpu_usage: f64,
        memory_usage: f64,
        disk_usage: f64,
        thresholds: &AlertThreshold,
    ) -> Vec<Alert> {
        let mut alerts = Vec::new();

        if let Some(cpu_threshold) = thresholds.cpu_percent {
            if cpu_usage > cpu_threshold {
                alerts.push(Alert {
                    metric: "cpu".to_string(),
                    current_value: cpu_usage,
                    threshold: cpu_threshold,
                    message: format!(
                        "CPU usage at {:.1}% exceeds threshold of {:.1}%",
                        cpu_usage, cpu_threshold
                    ),
                });
            }
        }

        if let Some(memory_threshold) = thresholds.memory_percent {
            if memory_usage > memory_threshold {
                alerts.push(Alert {
                    metric: "memory".to_string(),
                    current_value: memory_usage,
                    threshold: memory_threshold,
                    message: format!(
                        "Memory usage at {:.1}% exceeds threshold of {:.1}%",
                        memory_usage, memory_threshold
                    ),
                });
            }
        }

        if let Some(disk_threshold) = thresholds.disk_percent {
            if disk_usage > disk_threshold {
                alerts.push(Alert {
                    metric: "disk".to_string(),
                    current_value: disk_usage,
                    threshold: disk_threshold,
                    message: format!(
                        "Disk usage at {:.1}% exceeds threshold of {:.1}%",
                        disk_usage, disk_threshold
                    ),
                });
            }
        }

        if !alerts.is_empty() {
            warn!(count = alerts.len(), "monitoring thresholds exceeded");
        }

        alerts
    }
}

/// Dispatch alerts via the notification dispatcher.
///
/// Formats each alert into a [`NotificationMessage`] and broadcasts it to all
/// registered notification channels.
///
/// # Errors
///
/// Returns a [`MonitorError`] if formatting or dispatching fails.
#[instrument(skip(alerts, dispatcher), fields(alert_count = alerts.len()))]
pub async fn dispatch_alerts(
    alerts: &[Alert],
    server_name: &str,
    dispatcher: &oxploy_notifications::NotificationDispatcher,
) -> MonitorResult<()> {
    if alerts.is_empty() {
        return Ok(());
    }

    let body_lines: Vec<String> = alerts.iter().map(|a| format!("- {a}")).collect();
    let body =
        format!("Server \"{server_name}\" triggered {} alert(s):\n{}", alerts.len(), body_lines.join("\n"));

    let message = oxploy_notifications::NotificationMessage::new(
        format!("Server Alert: {server_name}"),
        body,
    )
    .severity(oxploy_notifications::Severity::Warn)
    .field("server", server_name.to_string())
    .field("event", oxploy_notifications::NotificationEvent::ServerThreshold.as_str().to_string());

    let results = dispatcher.broadcast(&message).await;
    let failures: Vec<_> = results.iter().filter(|(_, r)| r.is_err()).collect();

    if !failures.is_empty() {
        for (label, err) in &failures {
            warn!(channel = %label, error = ?err, "failed to dispatch alert");
        }
        // We still return Ok — partial delivery is acceptable for monitoring alerts.
        // The individual errors are already logged.
    }

    tracing::info!(
        dispatched = results.len() - failures.len(),
        failed = failures.len(),
        "alert dispatch complete"
    );

    Ok(())
}

/// Convenience: collect host metrics, evaluate thresholds, and dispatch alerts.
///
/// This is the main entry point for the monitoring background task.
/// It collects current host metrics, checks them against the given thresholds,
/// and dispatches notifications for any exceeded thresholds.
///
/// # Errors
///
/// Returns a [`MonitorError`] if metric collection or dispatching fails.
pub async fn evaluate_and_dispatch(
    thresholds: &AlertThreshold,
    server_name: &str,
    dispatcher: &oxploy_notifications::NotificationDispatcher,
) -> MonitorResult<Vec<Alert>> {
    if !thresholds.is_configured() {
        return Ok(Vec::new());
    }

    let metrics = crate::metrics::collect_host()?;

    let _cpu_pct = if metrics.memory_total_bytes > 0 {
        (metrics.memory_used_bytes as f64 / metrics.memory_total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let memory_pct = if metrics.memory_total_bytes > 0 {
        (metrics.memory_used_bytes as f64 / metrics.memory_total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let disk_pct = if metrics.disk_total_bytes > 0 {
        (metrics.disk_used_bytes as f64 / metrics.disk_total_bytes as f64) * 100.0
    } else {
        0.0
    };

    let alerts =
        AlertEvaluator::check_thresholds(metrics.cpu_percent, memory_pct, disk_pct, thresholds);

    if !alerts.is_empty() {
        dispatch_alerts(&alerts, server_name, dispatcher).await?;
    }

    Ok(alerts)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_alert_threshold_builder() {
        let t = AlertThreshold::new().with_cpu(85.0).with_memory(90.0).with_disk(95.0);

        assert_eq!(t.cpu_percent, Some(85.0));
        assert_eq!(t.memory_percent, Some(90.0));
        assert_eq!(t.disk_percent, Some(95.0));
        assert!(t.is_configured());
    }

    #[test]
    fn test_alert_threshold_default_is_empty() {
        let t = AlertThreshold::default();
        assert!(!t.is_configured());
    }

    #[test]
    fn test_threshold_clamps_to_range() {
        let t = AlertThreshold::new().with_cpu(-10.0).with_memory(150.0);
        assert_eq!(t.cpu_percent, Some(0.0));
        assert_eq!(t.memory_percent, Some(100.0));
    }

    #[test]
    fn test_no_alerts_when_below_threshold() {
        let thresholds = AlertThreshold::new().with_cpu(90.0).with_memory(80.0).with_disk(95.0);

        let alerts = AlertEvaluator::check_thresholds(50.0, 60.0, 70.0, &thresholds);
        assert!(alerts.is_empty());
    }

    #[test]
    fn test_alert_triggered_for_cpu() {
        let thresholds = AlertThreshold::new().with_cpu(80.0);

        let alerts = AlertEvaluator::check_thresholds(85.0, 50.0, 50.0, &thresholds);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].metric, "cpu");
        assert_eq!(alerts[0].current_value, 85.0);
        assert_eq!(alerts[0].threshold, 80.0);
    }

    #[test]
    fn test_alert_triggered_for_memory() {
        let thresholds = AlertThreshold::new().with_memory(70.0);

        let alerts = AlertEvaluator::check_thresholds(50.0, 75.0, 50.0, &thresholds);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].metric, "memory");
    }

    #[test]
    fn test_alert_triggered_for_disk() {
        let thresholds = AlertThreshold::new().with_disk(90.0);

        let alerts = AlertEvaluator::check_thresholds(50.0, 50.0, 92.0, &thresholds);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].metric, "disk");
    }

    #[test]
    fn test_multiple_alerts_triggered() {
        let thresholds = AlertThreshold::new().with_cpu(50.0).with_memory(50.0).with_disk(50.0);

        let alerts = AlertEvaluator::check_thresholds(80.0, 75.0, 90.0, &thresholds);
        assert_eq!(alerts.len(), 3);
    }

    #[test]
    fn test_alert_at_exact_threshold_does_not_trigger() {
        let thresholds = AlertThreshold::new().with_cpu(80.0);

        let alerts = AlertEvaluator::check_thresholds(80.0, 50.0, 50.0, &thresholds);
        assert!(alerts.is_empty());
    }

    #[test]
    fn test_alert_display() {
        let alert = Alert {
            metric: "cpu".to_string(),
            current_value: 92.5,
            threshold: 80.0,
            message: "CPU usage at 92.5% exceeds threshold of 80.0%".to_string(),
        };
        let display = format!("{}", &alert);
        assert!(display.contains("cpu"));
        assert!(display.contains("92.5%"));
        assert!(display.contains("80.0%"));
    }

    #[test]
    fn test_alert_threshold_serde_roundtrip() {
        let t = AlertThreshold::new().with_cpu(85.0).with_memory(90.0);

        let json = serde_json::to_string(&t).expect("serialize");
        let back: AlertThreshold = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.cpu_percent, Some(85.0));
        assert_eq!(back.memory_percent, Some(90.0));
        assert!(back.disk_percent.is_none());
    }

    #[test]
    fn test_alert_serde_roundtrip() {
        let alert = Alert {
            metric: "cpu".to_string(),
            current_value: 95.0,
            threshold: 90.0,
            message: "test alert".to_string(),
        };

        let json = serde_json::to_string(&alert).expect("serialize");
        let back: Alert = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.metric, "cpu");
        assert_eq!(back.current_value, 95.0);
    }
}
