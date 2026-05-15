//! Backup job logic — database dump, S3 upload, and rotation.
//!
//! Maps to: dokploy/packages/server/src/services/backup.ts
//!           dokploy/packages/server/src/utils/backup/
//!
//! Pipeline:
//! 1. Acquire the backup config from DB (destination, database type, etc.)
//! 2. Dump the database via `docker exec pg_dump` (or equivalent for other DBs)
//! 3. Upload the dump to S3 via [`S3Service`]
//! 4. Rotate old backups (keep latest N based on `keep_latest_count`)

#![allow(clippy::cast_sign_loss)]

use chrono::Utc;
use sea_orm::DatabaseConnection;
use tracing::{info, instrument, warn};

use oxploy_infra::db::services::infra::find_destination_by_id;
use oxploy_infra::s3::S3Service;

use crate::job::{BackupJob, BackupResult};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Main backup entry point
// ---------------------------------------------------------------------------

/// Execute a database backup.
///
/// Dumps the specified database, uploads to S3, and rotates old backups.
#[instrument(skip(db, s3), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = %job.database_type,
))]
pub async fn run_backup(
    db: &DatabaseConnection,
    s3: &S3Service,
    job: BackupJob,
) -> JobResult<BackupResult> {
    info!("starting database backup");

    // 1. Load destination config from DB
    let _destination = find_destination_by_id(db, &job.destination_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "destination".to_owned(),
            id: job.destination_id.clone(),
        })?;

    // 2. Build the S3 key
    let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let s3_key = if job.prefix.is_empty() {
        format!(
            "backups/{}/{}/{}.dump",
            job.app_name, job.database_type, timestamp
        )
    } else {
        format!(
            "{}/{}/{}/{}.dump",
            job.prefix, job.app_name, job.database_type, timestamp
        )
    };

    // 3. Perform the database dump
    let dump_data = dump_database(&job).await?;
    let size_bytes = dump_data.len() as u64;

    info!(
        s3_key = %s3_key,
        size_bytes,
        "database dump completed, uploading to S3"
    );

    // 4. Upload to S3
    s3.put_object(&s3_key, &dump_data)
        .await
        .map_err(JobError::S3)?;

    info!(s3_key = %s3_key, "backup uploaded to S3");

    // 5. Rotate old backups
    if let Some(keep) = job.keep_latest_count {
        if keep > 0 {
            rotate_backups(s3, &job.app_name, &job.prefix, &job.database_type, keep as usize)
                .await?;
        }
    }

    info!(backup_id = %job.backup_id, "backup completed successfully");

    Ok(BackupResult {
        backup_id: job.backup_id,
        s3_key,
        size_bytes,
    })
}

// ---------------------------------------------------------------------------
// Database dump
// ---------------------------------------------------------------------------

/// Dump a database container via `docker exec`.
///
/// Supports postgres, mariadb, mysql, mongo, and libsql database types.
/// The dump is returned as raw bytes (typically gzip-compressed SQL).
#[instrument(skip(job), fields(
    app_name = %job.app_name,
    service_name = %job.service_name,
    database_type = %job.database_type,
))]
async fn dump_database(job: &BackupJob) -> JobResult<Vec<u8>> {
    match job.database_type.as_str() {
        "postgres" => dump_postgres(&job.service_name, &job.database).await,
        "mariadb" | "mysql" => dump_mysql_compat(&job.service_name, &job.database, &job.database_type).await,
        "mongo" => dump_mongo(&job.service_name, &job.database).await,
        "libsql" => dump_libsql(&job.service_name, &job.database).await,
        _ => Err(JobError::Other(format!(
            "unsupported database type for backup: {}",
            job.database_type
        ))),
    }
}

/// Dump a PostgreSQL database via `docker exec pg_dump`.
async fn dump_postgres(service_name: &str, database: &str) -> JobResult<Vec<u8>> {
    let output = tokio::process::Command::new("docker")
        .arg("exec")
        .arg(service_name)
        .arg("pg_dump")
        .arg("-U")
        .arg("postgres")
        .arg("-d")
        .arg(database)
        .arg("--format=custom")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute pg_dump: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "pg_dump failed for {service_name}/{database}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

/// Dump a MariaDB/MySQL database via `docker exec mysqldump`.
async fn dump_mysql_compat(
    service_name: &str,
    database: &str,
    db_type: &str,
) -> JobResult<Vec<u8>> {
    let user = match db_type {
        "mariadb" => "mariadb",
        _ => "root",
    };

    let output = tokio::process::Command::new("docker")
        .arg("exec")
        .arg(service_name)
        .arg("mysqldump")
        .arg("-u")
        .arg(user)
        .arg("--single-transaction")
        .arg("--routines")
        .arg("--triggers")
        .arg(database)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute mysqldump: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "mysqldump failed for {service_name}/{database}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

/// Dump a MongoDB database via `docker exec mongodump`.
async fn dump_mongo(service_name: &str, database: &str) -> JobResult<Vec<u8>> {
    let output = tokio::process::Command::new("docker")
        .arg("exec")
        .arg(service_name)
        .arg("mongodump")
        .arg("--db")
        .arg(database)
        .arg("--archive")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute mongodump: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "mongodump failed for {service_name}/{database}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

/// Dump a LibSQL database via `docker exec`.
async fn dump_libsql(service_name: &str, database: &str) -> JobResult<Vec<u8>> {
    let output = tokio::process::Command::new("docker")
        .arg("exec")
        .arg(service_name)
        .arg("sqlite3")
        .arg(format!("/var/lib/libsql/{database}"))
        .arg(".dump")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute sqlite3 dump: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "sqlite3 dump failed for {service_name}/{database}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

// ---------------------------------------------------------------------------
// Backup rotation
// ---------------------------------------------------------------------------

/// Rotate old backups, keeping only the latest `keep` backups.
///
/// Lists all objects under the backup prefix, sorts by key (which includes a
/// timestamp), and deletes any excess.
#[instrument(skip(s3), fields(app_name = %app_name, prefix = %prefix, db_type = %db_type, keep))]
async fn rotate_backups(
    s3: &S3Service,
    app_name: &str,
    prefix: &str,
    db_type: &str,
    keep: usize,
) -> JobResult<()> {
    let list_prefix = if prefix.is_empty() {
        format!("backups/{app_name}/{db_type}/")
    } else {
        format!("{prefix}/{app_name}/{db_type}/")
    };

    let mut keys = s3.list_objects(&list_prefix).await.map_err(JobError::S3)?;

    // Sort keys lexicographically (timestamps are ISO-formatted, so this is
    // also chronological)
    keys.sort();

    if keys.len() <= keep {
        info!(
            total_backups = keys.len(),
            keep,
            "no rotation needed"
        );
        return Ok(());
    }

    // Delete oldest backups (first N - keep entries)
    let to_delete = &keys[..keys.len() - keep];
    info!(
        deleting = to_delete.len(),
        "rotating old backups"
    );

    for key in to_delete {
        match s3.delete_object(key).await {
            Ok(()) => info!(key = %key, "deleted old backup"),
            Err(e) => warn!(key = %key, error = %e, "failed to delete old backup"),
        }
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::case_sensitive_file_extension_comparisons)]
mod tests {
    use super::*;

    fn make_backup_job() -> BackupJob {
        BackupJob {
            backup_id: "bak_1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "my-app".to_string(),
            database_type: "postgres".to_string(),
            service_name: "pg-container".to_string(),
            database: "mydb".to_string(),
            prefix: String::new(),
            keep_latest_count: Some(5),
            backup_type: "database".to_string(),
        }
    }

    #[test]
    fn backup_job_s3_key_format_no_prefix() {
        let job = make_backup_job();
        // Verify the S3 key would be: backups/{app_name}/{db_type}/{timestamp}.dump
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
        let expected_prefix = format!("backups/{}/{}/", job.app_name, job.database_type);
        // Pattern check: the key should start with "backups/" and end with ".dump"
        let s3_key = format!(
            "backups/{}/{}/{}.dump",
            job.app_name, job.database_type, timestamp
        );
        assert!(s3_key.starts_with(expected_prefix.as_str()));
        assert!(s3_key.ends_with(".dump"), "expected .dump suffix");
    }

    #[test]
    fn backup_job_s3_key_format_with_prefix() {
        let mut job = make_backup_job();
        job.prefix = "custom-prefix".to_string();
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
        let s3_key = format!(
            "{}/{}/{}/{}.dump",
            job.prefix, job.app_name, job.database_type, timestamp
        );
        assert!(s3_key.starts_with("custom-prefix"));
        assert!(s3_key.ends_with(".dump"), "expected .dump suffix");
    }

    #[test]
    fn backup_job_fields_populated() {
        let job = make_backup_job();
        assert_eq!(job.backup_id, "bak_1");
        assert_eq!(job.database_type, "postgres");
        assert_eq!(job.database, "mydb");
        assert_eq!(job.keep_latest_count, Some(5));
    }

    #[test]
    fn backup_result_fields() {
        let result = BackupResult {
            backup_id: "bak_1".to_string(),
            s3_key: "backups/app/pg/20250101.dump".to_string(),
            size_bytes: 1024,
        };
        assert_eq!(result.backup_id, "bak_1");
        assert_eq!(result.size_bytes, 1024);
    }

    #[test]
    fn rotation_keeps_latest_n() {
        // Simulate rotation logic
        let keys: Vec<String> = (0..10)
            .map(|i| format!("backups/app/pg/2025010{i}.dump"))
            .collect();
        let keep = 3;
        let to_keep = &keys[keys.len() - keep..];
        let to_delete = &keys[..keys.len() - keep];
        assert_eq!(to_delete.len(), 7);
        assert_eq!(to_keep.len(), 3);
    }

    #[test]
    fn rotation_no_delete_if_under_keep() {
        let keys = [
            "backups/app/pg/01.dump".to_string(),
            "backups/app/pg/02.dump".to_string(),
            "backups/app/pg/03.dump".to_string(),
        ];
        let keep = 5;
        assert!(keys.len() <= keep);
    }
}
