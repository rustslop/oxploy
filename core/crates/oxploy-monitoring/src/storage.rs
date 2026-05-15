//! Monitoring sample storage — JSONL file-based persistence.
//!
//! Maps to: dokploy/server/utils/monitoring.ts — monitoring data persistence.
//!
//! Free tier: rolling JSONL files at `/etc/oxploy/monitoring/{appName}/data.jsonl`,
//! capped at 288 points (24 h at 5 min cadence).

use std::io;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::MonitorError;

/// Default maximum number of data points to retain per app.
///
/// 288 points at 5-minute cadence = 24 hours of monitoring data.
pub const DEFAULT_MAX_POINTS: usize = 288;

/// A single monitoring data sample for a container/application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitoringSample {
    /// Timestamp when this sample was collected.
    pub timestamp: DateTime<Utc>,
    /// CPU usage percentage.
    pub cpu_percent: f64,
    /// Memory usage in bytes.
    pub memory_bytes: u64,
    /// Memory limit in bytes.
    pub memory_limit_bytes: u64,
    /// Network bytes received since container start.
    pub network_rx_bytes: u64,
    /// Network bytes sent since container start.
    pub network_tx_bytes: u64,
}

/// File-based monitoring sample store.
///
/// Each application's samples are stored as JSON Lines in
/// `{base_dir}/{app_name}/data.jsonl`. The `rotate` method truncates
/// to the most recent `max_points` entries.
#[derive(Debug, Clone)]
pub struct SampleStore {
    /// Base directory for all monitoring data (e.g. `/etc/oxploy/monitoring`).
    base_dir: PathBuf,
}

impl SampleStore {
    /// Create a new `SampleStore` rooted at the given base directory.
    ///
    /// The base directory is created lazily on the first `store` call.
    #[must_use]
    pub const fn new(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    /// Returns the base directory path for monitoring data.
    #[must_use]
    pub fn base_dir(&self) -> &PathBuf {
        &self.base_dir
    }

    /// Append a monitoring sample to the application's JSONL file.
    ///
    /// Creates the app directory and file if they do not exist.
    ///
    /// # Errors
    ///
    /// Returns `MonitorError::Io` if the file cannot be created or written,
    /// or `MonitorError::Json` if the sample cannot be serialized.
    #[instrument(skip(self, sample), fields(app_name, timestamp = %sample.timestamp))]
    pub fn store(&self, app_name: &str, sample: &MonitoringSample) -> Result<(), MonitorError> {
        use std::io::Write;

        let app_dir = self.base_dir.join(app_name);
        std::fs::create_dir_all(&app_dir)?;

        let file_path = app_dir.join("data.jsonl");

        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&file_path)?;

        let line = serde_json::to_string(sample)?;
        writeln!(file, "{line}")?;

        Ok(())
    }

    /// Load all monitoring samples for an application from its JSONL file.
    ///
    /// Returns an empty vector if the file does not exist or is empty.
    /// Malformed lines are silently skipped.
    #[instrument(skip(self), fields(app_name))]
    pub fn load(&self, app_name: &str) -> Vec<MonitoringSample> {
        let file_path = self.base_dir.join(app_name).join("data.jsonl");

        let contents = match std::fs::read_to_string(&file_path) {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => {
                warn!(error = %e, path = %file_path.display(), "failed to read monitoring data");
                return Vec::new();
            }
        };

        contents
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                serde_json::from_str(line)
                    .map_err(|e| {
                        warn!(error = %e, "skipping malformed monitoring sample line");
                        e
                    })
                    .ok()
            })
            .collect()
    }

    /// Rotate the monitoring data for an application, keeping only the last `max_points`.
    ///
    /// Reads all samples, drops the oldest entries exceeding `max_points`,
    /// and rewrites the file atomically. If the file has fewer than `max_points`
    /// entries, this is a no-op.
    ///
    /// # Errors
    ///
    /// Returns `MonitorError::Io` if the file cannot be read or written,
    /// or `MonitorError::Json` if samples cannot be serialized.
    #[instrument(skip(self), fields(app_name, max_points))]
    pub fn rotate(&self, app_name: &str, max_points: usize) -> Result<(), MonitorError> {
        let file_path = self.base_dir.join(app_name).join("data.jsonl");

        if !file_path.exists() {
            return Ok(());
        }

        let samples = self.load(app_name);

        if samples.len() <= max_points {
            return Ok(());
        }

        let truncated: Vec<_> = samples
            .into_iter()
            .rev()
            .take(max_points)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        // Write atomically: write to a temp file, then rename.
        let file_name = file_path
            .file_name()
            .map_or_else(|| "data.jsonl".to_string(), |n| n.to_string_lossy().to_string());
        let temp_path = file_path.with_file_name(format!(".{file_name}.tmp"));

        use std::io::Write;

        let mut temp_file = std::fs::File::create(&temp_path)?;

        for sample in &truncated {
            let line = serde_json::to_string(sample)?;
            writeln!(temp_file, "{line}")?;
        }

        // Ensure all data is flushed before rename.
        temp_file.flush()?;

        // Atomic rename.
        std::fs::rename(&temp_path, &file_path)?;

        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::cast_precision_loss)]
mod tests {
    use super::*;
    use std::fs;

    fn make_temp_store() -> (tempfile::TempDir, SampleStore) {
        let tmp = tempfile::tempdir().expect("failed to create temp dir");
        let store = SampleStore::new(tmp.path().to_path_buf());
        (tmp, store)
    }

    fn make_sample(cpu: f64, mem: u64) -> MonitoringSample {
        MonitoringSample {
            timestamp: Utc::now(),
            cpu_percent: cpu,
            memory_bytes: mem,
            memory_limit_bytes: 1_000_000_000,
            network_rx_bytes: 100,
            network_tx_bytes: 200,
        }
    }

    #[test]
    fn test_store_and_load_roundtrip() {
        let (_tmp, store) = make_temp_store();
        let sample = make_sample(45.5, 512_000_000);

        store.store("myapp", &sample).expect("store failed");
        let loaded = store.load("myapp");

        assert_eq!(loaded.len(), 1);
        assert!((loaded[0].cpu_percent - 45.5).abs() < 0.01);
        assert_eq!(loaded[0].memory_bytes, 512_000_000);
    }

    #[test]
    fn test_store_creates_directory() {
        let (_tmp, store) = make_temp_store();
        let sample = make_sample(10.0, 100);

        store.store("nested/app", &sample).expect("store failed");
        let loaded = store.load("nested/app");

        assert_eq!(loaded.len(), 1);
    }

    #[test]
    fn test_load_nonexistent_returns_empty() {
        let (_tmp, store) = make_temp_store();
        let loaded = store.load("does-not-exist");
        assert!(loaded.is_empty());
    }

    #[test]
    fn test_rotate_truncates_oldest() {
        let (_tmp, store) = make_temp_store();

        // Store 10 samples.
        for i in 0..10u64 {
            let sample = make_sample(i as f64, i * 100);
            store.store("rotapp", &sample).expect("store failed");
        }

        // Rotate to keep only 5.
        store.rotate("rotapp", 5).expect("rotate failed");

        let loaded = store.load("rotapp");
        assert_eq!(loaded.len(), 5);

        // The last 5 samples should be kept (indices 5..9).
        assert!((loaded[0].cpu_percent - 5.0).abs() < 0.01);
        assert!((loaded[4].cpu_percent - 9.0).abs() < 0.01);
    }

    #[test]
    fn test_rotate_noop_when_under_limit() {
        let (_tmp, store) = make_temp_store();

        for i in 0..3u64 {
            let sample = make_sample(i as f64, i * 100);
            store.store("smallapp", &sample).expect("store failed");
        }

        store.rotate("smallapp", 100).expect("rotate failed");

        let loaded = store.load("smallapp");
        assert_eq!(loaded.len(), 3);
    }

    #[test]
    fn test_rotate_nonexistent_file_noop() {
        let (_tmp, store) = make_temp_store();
        store.rotate("noexist", 10).expect("rotate on nonexistent file should succeed");
    }

    #[test]
    fn test_skip_malformed_lines() {
        use std::io::Write;

        let (_tmp, store) = make_temp_store();

        // Write a good sample, then append garbage.
        let sample = make_sample(1.0, 1);
        store.store("badapp", &sample).expect("store failed");

        let file_path = store.base_dir.join("badapp").join("data.jsonl");
        fs::OpenOptions::new()
            .append(true)
            .open(&file_path)
            .expect("open failed")
            .write_all(b"this is not json\n")
            .expect("write failed");

        let loaded = store.load("badapp");
        assert_eq!(loaded.len(), 1);
        assert!((loaded[0].cpu_percent - 1.0).abs() < 0.01);
    }
}
