//! Backup job logic.

use crate::{JobError, JobResult};

/// Backup configuration.
#[derive(Debug, Clone)]
pub struct BackupConfig {
    /// Service ID to back up.
    pub service_id: String,
    /// Database name.
    pub database: Option<String>,
    /// S3 bucket.
    pub bucket: String,
    /// S3 endpoint.
    pub endpoint: Option<String>,
    /// S3 region.
    pub region: Option<String>,
    /// Retention count.
    pub retention: Option<i32>,
}

/// Execute a backup.
pub async fn run_backup(config: BackupConfig) -> JobResult<String> {
    // TODO: Dump database, upload to S3, rotate old backups
    Ok(format!("backup completed for {}", config.service_id))
}
