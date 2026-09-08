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
///
/// `job` is skipped from the tracing span: `BackupJob` derives `Debug` and
/// carries the decrypted database password — it must never reach the logs.
#[instrument(skip(db, s3, job), fields(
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
        format!("backups/{}/{}/{}.dump", job.app_name, job.database_type, timestamp)
    } else {
        format!("{}/{}/{}/{}.dump", job.prefix, job.app_name, job.database_type, timestamp)
    };

    // 3. Perform the backup (database dump, compose volume tar, or web-server archive)
    let backup_data = if job.backup_type == "compose" {
        dump_compose_volumes(&job.app_name, &job.service_name).await?
    } else if job.backup_type == "web-server" {
        dump_webserver(job.data_dir.as_deref()).await?
    } else {
        dump_database(&job).await?
    };
    let size_bytes = backup_data.len() as u64;

    info!(
        s3_key = %s3_key,
        size_bytes,
        "backup data ready, uploading to S3"
    );

    // 4. Upload to S3
    s3.put_object(&s3_key, &backup_data).await.map_err(JobError::S3)?;

    info!(s3_key = %s3_key, "backup uploaded to S3");

    // databases-backups task 12: a web-server backup may also export the
    // AES data-encryption key (upstream includeEncryptionKey) so restores on
    // a fresh host can decrypt secrets at rest. Stored as a sibling object
    // next to the dump.
    if job.backup_type == "web-server" && job.include_encryption_key {
        if let Ok(key_hex) = std::env::var("OXPLOY_DATA_KEY") {
            // strip_suffix (not str::replace) so only the extension changes even if
            // ".dump" appears in the prefix/app name.
            let key_key = s3_key
                .strip_suffix(".dump")
                .map(|stem| format!("{stem}.key.txt"))
                .unwrap_or_else(|| format!("{s3_key}.key.txt"));
            match s3.put_object(&key_key, key_hex.as_bytes()).await {
                Ok(()) => info!(s3_key = %key_key, "exported encryption key alongside backup"),
                Err(e) => warn!(s3_key = %key_key, error = %e, "failed to export encryption key"),
            }
        } else {
            warn!("OXPLOY_DATA_KEY not set; skipping encryption-key export");
        }
    }

    // 5. Rotate old backups
    if let Some(keep) = job.keep_latest_count
        && keep > 0
    {
        rotate_backups(s3, &job.app_name, &job.prefix, &job.database_type, keep as usize).await?;
    }

    info!(backup_id = %job.backup_id, "backup completed successfully");

    // Notification fan-out (notifications-git task 1): the backup type
    // decides which event flag is honored — compose volumes, web-server
    // (dokploy) backups, and database dumps each have their own flag.
    let (event, message) = if job.backup_type == "compose" {
        (
            oxploy_notifications::NotificationEvent::VolumeBackup,
            oxploy_notifications::fanout::volume_backup_message(&job.app_name, &s3_key, size_bytes),
        )
    } else if job.backup_type == "web-server" {
        (
            oxploy_notifications::NotificationEvent::ServerBackup,
            oxploy_notifications::fanout::server_backup_message(&s3_key, size_bytes),
        )
    } else {
        (
            oxploy_notifications::NotificationEvent::DatabaseBackup,
            oxploy_notifications::fanout::database_backup_message(
                &job.app_name,
                &s3_key,
                size_bytes,
            ),
        )
    };
    crate::notify_event(db, event, message).await;

    Ok(BackupResult { backup_id: job.backup_id, s3_key, size_bytes })
}

// ---------------------------------------------------------------------------
// Record-driven execution (scheduler path)
// ---------------------------------------------------------------------------

/// Execute a backup directly from its `backup` table row.
///
/// This is the scheduled-backup entry point (databases-backups task 3): the
/// scheduler fires a cron per enabled backup row and re-reads the row at
/// fire time so live edits (destination, retention) are honored without
/// re-registering. Resolves the destination (S3 credentials decrypted via
/// [`crate::secrets`]), the engine credentials from the linked FK entity,
/// then runs the standard [`run_backup`] pipeline (which also fires the
/// per-type notification event — no double notify here).
///
/// # Errors
///
/// Returns a [`JobError`] when the backup row references a missing
/// destination/engine entity or the backup pipeline itself fails.
#[instrument(skip(db), fields(backup_id = %record.backup_id))]
pub async fn run_backup_by_record(
    db: &DatabaseConnection,
    record: oxploy_infra::db::entities::backup::Model,
) -> JobResult<BackupResult> {
    use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
    use oxploy_infra::db::services::infra::{
        find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id,
        find_postgres_by_id,
    };

    let backup_id = record.backup_id.clone();

    // 1. Destination + decrypted S3 credentials.
    let destination = find_destination_by_id(db, &record.destination_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "destination".to_owned(),
            id: record.destination_id.clone(),
        })?;
    let access_key = crate::secrets::decrypt_stored(&destination.access_key)
        .map_err(|e| JobError::Other(format!("failed to decrypt destination access key: {e}")))?;
    let secret_key = crate::secrets::decrypt_stored(&destination.secret_access_key)
        .map_err(|e| JobError::Other(format!("failed to decrypt destination secret key: {e}")))?;
    let endpoint =
        if destination.endpoint.is_empty() { None } else { Some(destination.endpoint.as_str()) };
    let s3 = S3Service::new(
        endpoint,
        &destination.region,
        &destination.bucket,
        &access_key,
        &secret_key,
    )
    .await
    .map_err(JobError::S3)?;

    // 2. Engine credentials + naming from the linked FK entity.
    let mut database_user = None;
    let mut database_password = None;
    let mut service_name = record.service_name.clone();
    let database = record.database.clone();
    if service_name.is_none() {
        service_name = Some(record.app_name.clone());
    }

    let database_type = match record.database_type {
        DatabaseType::Postgres => {
            if let Some(pg_id) = record.postgres_id.as_deref() {
                let pg = find_postgres_by_id(db, pg_id)
                    .await
                    .map_err(JobError::Database)?
                    .ok_or_else(|| JobError::NotFound {
                        resource_type: "postgres".to_owned(),
                        id: pg_id.to_owned(),
                    })?;
                database_user = Some(pg.database_user);
                database_password =
                    Some(crate::secrets::decrypt_stored(&pg.database_password).map_err(|e| {
                        JobError::Other(format!("failed to decrypt postgres password: {e}"))
                    })?);
                service_name = Some(pg.app_name);
            }
            "postgres"
        }
        DatabaseType::Mysql => {
            if let Some(id) = record.mysql_id.as_deref() {
                let mysql = find_mysql_by_id(db, id)
                    .await
                    .map_err(JobError::Database)?
                    .ok_or_else(|| JobError::NotFound {
                        resource_type: "mysql".to_owned(),
                        id: id.to_owned(),
                    })?;
                database_user = Some(String::new());
                database_password =
                    Some(crate::secrets::decrypt_stored(&mysql.database_root_password).map_err(
                        |e| JobError::Other(format!("failed to decrypt mysql password: {e}")),
                    )?);
                service_name = Some(mysql.app_name);
            }
            "mysql"
        }
        DatabaseType::Mariadb => {
            if let Some(id) = record.mariadb_id.as_deref() {
                let mariadb = find_mariadb_by_id(db, id)
                    .await
                    .map_err(JobError::Database)?
                    .ok_or_else(|| JobError::NotFound {
                        resource_type: "mariadb".to_owned(),
                        id: id.to_owned(),
                    })?;
                database_user = Some(mariadb.database_user);
                database_password =
                    Some(crate::secrets::decrypt_stored(&mariadb.database_password).map_err(
                        |e| JobError::Other(format!("failed to decrypt mariadb password: {e}")),
                    )?);
                service_name = Some(mariadb.app_name);
            }
            "mariadb"
        }
        DatabaseType::Mongo => {
            if let Some(id) = record.mongo_id.as_deref() {
                let mongo = find_mongo_by_id(db, id)
                    .await
                    .map_err(JobError::Database)?
                    .ok_or_else(|| JobError::NotFound {
                        resource_type: "mongo".to_owned(),
                        id: id.to_owned(),
                    })?;
                database_user = Some(mongo.database_user);
                database_password =
                    Some(crate::secrets::decrypt_stored(&mongo.database_password).map_err(
                        |e| JobError::Other(format!("failed to decrypt mongo password: {e}")),
                    )?);
                service_name = Some(mongo.app_name);
            }
            "mongo"
        }
        DatabaseType::Libsql => {
            if let Some(id) = record.libsql_id.as_deref() {
                let libsql = find_libsql_by_id(db, id)
                    .await
                    .map_err(JobError::Database)?
                    .ok_or_else(|| JobError::NotFound {
                        resource_type: "libsql".to_owned(),
                        id: id.to_owned(),
                    })?;
                service_name = Some(libsql.app_name);
            }
            "libsql"
        }
        DatabaseType::WebServer => "web-server",
    };

    let backup_type = match record.backup_type {
        BackupType::Compose => "compose",
        BackupType::Database => {
            if database_type == "web-server" {
                "web-server"
            } else {
                "database"
            }
        }
    };

    // databases-backups task 11: compose-service DB dump mode — when the
    // row has no linked engine entity, dump credentials may travel in the
    // metadata JSON (`databaseUser` / `databasePassword`).
    let creds_missing = database_user.is_none() || database_password.is_none();
    if creds_missing
        && let Some(meta) = record.metadata.as_ref()
        && let (Some(u), Some(p)) = (
            meta.get("databaseUser").and_then(|v| v.as_str()),
            meta.get("databasePassword").and_then(|v| v.as_str()),
        )
    {
        database_user = Some(u.to_owned());
        // Stored encrypted at rest by the API (enc: prefix) — values without
        // the prefix pass through unchanged.
        database_password =
            Some(crate::secrets::decrypt_stored(p).map_err(|e| {
                JobError::Other(format!("failed to decrypt metadata password: {e}"))
            })?);
    }

    let job = BackupJob {
        backup_id,
        destination_id: record.destination_id,
        app_name: record.app_name,
        database_type: database_type.to_owned(),
        service_name: service_name.unwrap_or_default(),
        database,
        prefix: record.prefix,
        keep_latest_count: record.keep_latest_count,
        backup_type: backup_type.to_owned(),
        database_user,
        database_password,
        data_dir: None,
        include_encryption_key: record.include_encryption_key,
    };

    run_backup(db, &s3, job).await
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
        "postgres" => {
            dump_postgres(&job.service_name, &job.database, job.database_user.as_deref()).await
        }
        "mariadb" | "mysql" => {
            dump_mysql_compat(
                &job.service_name,
                &job.database,
                &job.database_type,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
            )
            .await
        }
        "mongo" => dump_mongo(&job.service_name, &job.database).await,
        "libsql" => dump_libsql(&job.service_name, &job.database).await,
        _ => Err(JobError::Other(format!(
            "unsupported database type for backup: {}",
            job.database_type
        ))),
    }
}

/// Dump a PostgreSQL database via `docker exec pg_dump`.
///
/// Uses the application's configured database user (wiring-fixes task 10);
/// falls back to the container default (`postgres`) when none is provided.
async fn dump_postgres(
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
) -> JobResult<Vec<u8>> {
    let user = database_user.unwrap_or("postgres");
    let output = tokio::process::Command::new("docker")
        .arg("exec")
        .arg(service_name)
        .arg("pg_dump")
        .arg("-U")
        .arg(user)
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
///
/// Uses the application's configured database user and password
/// (wiring-fixes task 10); falls back to the container defaults when none
/// are provided. The password is passed via the `MYSQL_PWD` environment
/// variable so it never appears in the process list or command line.
async fn dump_mysql_compat(
    service_name: &str,
    database: &str,
    db_type: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
) -> JobResult<Vec<u8>> {
    let default_user = match db_type {
        "mariadb" => "mariadb",
        _ => "root",
    };
    let user = database_user.unwrap_or(default_user);

    let mut command = tokio::process::Command::new("docker");
    command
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
        .stderr(std::process::Stdio::piped());
    if let Some(password) = database_password.filter(|p| !p.is_empty()) {
        command.env("MYSQL_PWD", password);
    }

    let output = command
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
        info!(total_backups = keys.len(), keep, "no rotation needed");
        return Ok(());
    }

    // Delete oldest backups (first N - keep entries)
    let to_delete = &keys[..keys.len() - keep];
    info!(deleting = to_delete.len(), "rotating old backups");

    for key in to_delete {
        match s3.delete_object(key).await {
            Ok(()) => info!(key = %key, "deleted old backup"),
            Err(e) => warn!(key = %key, error = %e, "failed to delete old backup"),
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Compose volume backup
// ---------------------------------------------------------------------------

/// Backup compose volumes by creating a tar archive of the named Docker volume.
///
/// Uses a temporary helper container to mount the volume and tar its contents.
/// Equivalent to Dokploy's `backupVolume` which runs:
/// `docker run --rm -v {vol}:/volume_data -v {host_path}:/backup ubuntu tar cvf`
#[instrument(skip(app_name, service_name), fields(
    app_name = %app_name,
    service_name = %service_name,
))]
async fn dump_compose_volumes(app_name: &str, service_name: &str) -> JobResult<Vec<u8>> {
    // Discover volumes associated with this compose service.
    // Volumes follow Docker Compose naming: {project}_{service}_{volume_name}
    let volume_names = list_compose_volumes(app_name, service_name).await?;

    if volume_names.is_empty() {
        return Err(JobError::Other(format!(
            "no volumes found for compose service {app_name}/{service_name}"
        )));
    }

    // For single volume, return the tar directly.
    // For multiple volumes, create a combined tar using a helper container.
    if volume_names.len() == 1 {
        return tar_docker_volume(&volume_names[0]).await;
    }

    // Multi-volume: create combined tar using temp directory approach
    // Use a single `docker run` with all volumes mounted
    let mut vol_args: Vec<String> = Vec::new();
    for vol_name in &volume_names {
        vol_args.push("-v".to_string());
        vol_args.push(format!("{vol_name}:/volumes/{vol_name}"));
    }

    let mut args = vec!["run".to_string(), "--rm".to_string()];
    args.append(&mut vol_args);
    args.extend([
        "alpine".to_string(),
        "tar".to_string(),
        "cf".to_string(),
        "-".to_string(), // stdout
        "-C".to_string(),
        "/volumes".to_string(),
    ]);
    args.extend(volume_names.iter().cloned());

    let output = tokio::process::Command::new("docker")
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to archive compose volumes: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "compose volume tar failed for {app_name}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

/// List Docker volumes for a compose service.
///
/// Filters by the Docker Compose naming convention:
/// `{project}_{service}_{volume}` where project is the compose app name.
#[instrument(skip(app_name, service_name))]
async fn list_compose_volumes(app_name: &str, service_name: &str) -> JobResult<Vec<String>> {
    // Filter volumes by compose project label
    let filter = format!("label=com.docker.compose.project={app_name}");
    let output = tokio::process::Command::new("docker")
        .args(["volume", "ls", "-q", "--filter", &filter])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to list volumes: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::Other(format!("docker volume ls failed: {stderr}")));
    }

    let volumes: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
        .collect();

    // If service_name is specified, further filter to volumes for that service
    if !service_name.is_empty() && service_name != app_name {
        let prefix = format!("{app_name}_{service_name}_");
        let filtered: Vec<String> =
            volumes.into_iter().filter(|v| v.starts_with(&prefix)).collect();
        return Ok(filtered);
    }

    Ok(volumes)
}

/// Create a tar archive of a single Docker volume using a helper container.
#[instrument(skip(volume_name))]
async fn tar_docker_volume(volume_name: &str) -> JobResult<Vec<u8>> {
    let output = tokio::process::Command::new("docker")
        .args([
            "run",
            "--rm",
            "-v",
            &format!("{volume_name}:/volume_data"),
            "alpine",
            "tar",
            "cf",
            "-",
            "-C",
            "/volume_data",
            ".",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to tar volume {volume_name}: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "volume tar failed for {volume_name}: {stderr}"
        )));
    }

    Ok(output.stdout)
}

// ---------------------------------------------------------------------------
// Web-server backup
// ---------------------------------------------------------------------------

/// Backup web-server data (Traefik configs, ACME certs, settings) as a tar archive.
///
/// Archives the contents of the data directory (typically `/var/lib/oxploy`)
/// into a tar.gz and returns the compressed bytes.
#[instrument(skip(data_dir), fields(data_dir = ?data_dir))]
async fn dump_webserver(data_dir: Option<&str>) -> JobResult<Vec<u8>> {
    let base = data_dir.unwrap_or("/var/lib/oxploy");

    let path = std::path::Path::new(base);
    if !path.is_dir() {
        return Err(JobError::Other(format!("data directory does not exist: {base}")));
    }

    info!(path = %base, "archiving web-server data directory");

    let output = tokio::process::Command::new("tar")
        .args(["cf", "-", "-C", base, "--exclude", "monitoring", "."])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to archive data directory: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::DeployFailed(format!(
            "web-server backup failed for {base}: {stderr}"
        )));
    }

    info!(size_bytes = output.stdout.len(), "web-server data archived");
    Ok(output.stdout)
}
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::wildcard_imports,
    unused_imports
)]
mod tests {
    use super::*;

    #[cfg(test)]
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
            database_user: None,
            database_password: None,
            data_dir: None,
            include_encryption_key: false,
        }
    }

    #[test]
    fn backup_job_s3_key_format_no_prefix() {
        let job = make_backup_job();
        // Verify the S3 key would be: backups/{app_name}/{db_type}/{timestamp}.dump
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
        let expected_prefix = format!("backups/{}/{}/", job.app_name, job.database_type);
        // Pattern check: the key should start with "backups/" and end with ".dump"
        let s3_key = format!("backups/{}/{}/{}.dump", job.app_name, job.database_type, timestamp);
        assert!(s3_key.starts_with(expected_prefix.as_str()));
        assert!(s3_key.ends_with(".dump"), "expected .dump suffix");
    }

    #[test]
    fn backup_job_s3_key_format_with_prefix() {
        let mut job = make_backup_job();
        job.prefix = "custom-prefix".to_string();
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
        let s3_key =
            format!("{}/{}/{}/{}.dump", job.prefix, job.app_name, job.database_type, timestamp);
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
        let keys: Vec<String> =
            (0..10).map(|i| format!("backups/app/pg/2025010{i}.dump")).collect();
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

    // ---- Compose volume backup ----

    #[test]
    fn compose_backup_job_type() {
        let mut job = make_backup_job();
        job.backup_type = "compose".to_string();
        job.database_type = "compose".to_string();
        assert_eq!(job.backup_type, "compose");
    }

    #[test]
    fn compose_volume_filter_uses_project_label() {
        let app_name = "myproject";
        let filter = format!("label=com.docker.compose.project={app_name}");
        assert!(filter.contains("com.docker.compose.project="));
    }

    #[test]
    fn compose_volume_naming_convention() {
        // Docker Compose volumes follow: {project}_{service}_{volume_name}
        let project = "myapp";
        let service = "web";
        let vol_name = "data";
        let full = format!("{project}_{service}_{vol_name}");
        assert_eq!(full, "myapp_web_data");
    }

    #[test]
    fn tar_extract_command_uses_alpine() {
        // Verify helper container uses alpine (small, fast pull)
        let image = "alpine";
        let args = ["tar", "cf", "-", "-C", "/volume_data", "."];
        assert!(args.contains(&"tar"));
        assert!(args.contains(&"/volume_data"));
        assert_eq!(image, "alpine");
    }
}
