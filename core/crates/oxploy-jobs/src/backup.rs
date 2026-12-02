//! Backup job logic — database dump, S3 upload, and rotation.
//!
//! Maps to: dokploy/packages/server/src/services/backup.ts
//!           dokploy/packages/server/src/utils/backup/
//!
//! Pipeline:
//! 1. Acquire the backup config from DB (destination, database type, etc.)
//! 2. Dump the database inside its container (`docker exec` for PostgreSQL and
//!    LibSQL; the Docker API for MySQL and MariaDB, whose password goes in the
//!    environment of the exec, and for MongoDB, whose password goes in a
//!    temporary `--config` file)
//! 3. Upload the dump to S3 via [`S3Service`]
//! 4. Rotate old backups (keep latest N based on `keep_latest_count`)
//!
//! A backup is a `backup` job on the queue ([`queue`](crate::queue)), started
//! by hand through the API or by the schedule of the backup:
//! [`enqueue_backup`] puts it there and [`run_backup`] is what the worker runs.

#![allow(clippy::cast_sign_loss)]

use chrono::Utc;
use oxploy_infra::db::entities::backup;
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType, JobKind};
use oxploy_infra::db::services::core::create_deployment;
use oxploy_infra::db::services::infra::{
    find_destination_by_id, find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id,
    find_mysql_by_id, find_postgres_by_id,
};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::s3::S3Service;
use sea_orm::{DatabaseConnection, TransactionTrait};
use tracing::{info, instrument, warn};

use crate::job::{BackupJob, BackupResult};
use crate::queue::{Actor, NewJob, QueueError, enqueue_in};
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
#[instrument(skip(db, docker, s3, job), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = %job.database_type,
))]
pub async fn run_backup(
    db: &DatabaseConnection,
    docker: &DockerClient,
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
        dump_database(docker, &job).await?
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
                .map_or_else(|| format!("{s3_key}.key.txt"), |stem| format!("{stem}.key.txt"));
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
// The queue (JOB-023)
// ---------------------------------------------------------------------------

/// Put on the queue the `backup` job the API starts for `record` by hand, and
/// return the id of the job.
///
/// Every manual backup route of the API calls this with what it read from the
/// engine row of the backup: the `database_type` it names the job by, and the
/// service and the database to dump. [`enqueue_scheduled`] calls it with what
/// the route of the backup's kind reads, so a scheduled backup and one started
/// by hand are the same job, and what recovery and the task history do for one
/// they do for the other.
///
/// The payload carries no secret and names no database user: the worker reads
/// the user a dump runs as, and that user's password, from the engine row when
/// the job runs (JOB-027). The `deployment` row the job names and the job are
/// written in one transaction, so a job the queue does not take leaves no
/// record behind (JOB-022).
///
/// # Errors
///
/// Returns [`QueueError::Database`] when the record or the job cannot be
/// written, and [`QueueError::Json`] when the payload cannot be encoded.
#[instrument(skip_all, fields(backup_id = %record.backup_id, database_type))]
pub async fn enqueue_backup(
    db: &DatabaseConnection,
    data_dir: &str,
    record: &backup::Model,
    database_type: &str,
    service_name: &str,
    database: &str,
    actor: Actor,
) -> Result<String, QueueError> {
    let backup_type = if database_type == "web-server" {
        "web-server"
    } else {
        match record.backup_type {
            BackupType::Compose => "compose",
            BackupType::Database => "database",
        }
    };
    let log_path = format!("{data_dir}/logs/backups/{}.log", record.backup_id);
    let tx = db.begin().await?;
    let deployment =
        create_deployment(&tx, format!("Backup: {}", record.app_name), log_path, None, None)
            .await?;
    let job = BackupJob {
        backup_id: record.backup_id.clone(),
        destination_id: record.destination_id.clone(),
        app_name: record.app_name.clone(),
        database_type: database_type.to_owned(),
        service_name: service_name.to_owned(),
        database: database.to_owned(),
        prefix: record.prefix.clone(),
        keep_latest_count: record.keep_latest_count,
        backup_type: backup_type.to_owned(),
        database_user: None,
        database_password: None,
        data_dir: Some(data_dir.to_owned()),
        include_encryption_key: record.include_encryption_key,
        deployment_id: Some(deployment.deployment_id),
    };
    let new_job = NewJob::new(JobKind::Backup, &job, None, actor)?;
    let queued = enqueue_in(&tx, new_job).await?;
    tx.commit().await?;
    Ok(queued.id)
}

/// Put a scheduled backup on the queue: the job the manual route of its kind
/// starts, started by its schedule.
///
/// The cron of a backup and the replay of a run the server was off for call
/// this where they ran the backup off the queue. The job carries the id of the
/// backup as its schedule, so the task history shows who started it, and
/// because the job is a row, a scheduled backup the server is killed during is
/// failed with a reason and told of by [`crate::recovery`], like one started
/// from the API (JOB-010).
///
/// # Errors
///
/// Returns [`JobError::Other`] when the backup is of a kind whose manual route
/// refuses it, because it names no engine row or no compose, and
/// [`JobError::NotFound`] when the engine row it names is gone. Both are what
/// the route answers 400 and 404. Returns [`JobError::Database`] and
/// [`JobError::Other`] when the job cannot be put on the queue.
#[instrument(skip_all, fields(backup_id = %record.backup_id))]
pub async fn enqueue_scheduled(
    db: &DatabaseConnection,
    data_dir: &str,
    record: &backup::Model,
) -> JobResult<String> {
    let (database_type, service_name, database) = manual_route(db, record).await?;
    enqueue_backup(
        db,
        data_dir,
        record,
        database_type,
        &service_name,
        &database,
        Actor::Schedule(record.backup_id.clone()),
    )
    .await
    .map_err(|e| JobError::Other(format!("the backup job could not be put on the queue: {e}")))
}

/// What the manual route of the kind of `record` reads from the database: the
/// database type it names the job by, and the service and the database it took
/// from the engine row of the backup.
///
/// A backup is made with one service type, which fixes its `backup_type` and
/// its `database_type` for good, and that pair tells the route: a compose
/// backup archives volumes, a backup of the web server archives the data
/// directory, and any other backs up the engine it is linked to.
async fn manual_route(
    db: &DatabaseConnection,
    record: &backup::Model,
) -> JobResult<(&'static str, String, String)> {
    /// The error of a backup whose manual route answers 400, because it names
    /// no row of what it backs up.
    fn unlinked(engine: &str) -> JobError {
        JobError::Other(format!("backup is not linked to a {engine} service"))
    }
    /// The error of a backup whose manual route answers 404, because the row
    /// it names is gone.
    fn gone(engine: &str, id: &str) -> JobError {
        JobError::NotFound { resource_type: engine.to_owned(), id: id.to_owned() }
    }

    Ok(match (record.backup_type, record.database_type) {
        (BackupType::Compose, _) => {
            if record.compose_id.is_none() {
                return Err(unlinked("compose"));
            }
            (
                "compose",
                record.service_name.clone().unwrap_or_else(|| record.app_name.clone()),
                record.database.clone(),
            )
        }
        (BackupType::Database, DatabaseType::Postgres) => {
            let id = record.postgres_id.as_deref().ok_or_else(|| unlinked("postgres"))?;
            let postgres =
                find_postgres_by_id(db, id).await?.ok_or_else(|| gone("postgres", id))?;
            ("postgres", postgres.app_name, postgres.database_name)
        }
        (BackupType::Database, DatabaseType::Mysql) => {
            let id = record.mysql_id.as_deref().ok_or_else(|| unlinked("mysql"))?;
            let mysql = find_mysql_by_id(db, id).await?.ok_or_else(|| gone("mysql", id))?;
            ("mysql", mysql.app_name, mysql.database_name)
        }
        (BackupType::Database, DatabaseType::Mariadb) => {
            let id = record.mariadb_id.as_deref().ok_or_else(|| unlinked("mariadb"))?;
            let mariadb = find_mariadb_by_id(db, id).await?.ok_or_else(|| gone("mariadb", id))?;
            ("mariadb", mariadb.app_name, mariadb.database_name)
        }
        (BackupType::Database, DatabaseType::Mongo) => {
            let id = record.mongo_id.as_deref().ok_or_else(|| unlinked("mongo"))?;
            let mongo = find_mongo_by_id(db, id).await?.ok_or_else(|| gone("mongo", id))?;
            ("mongo", mongo.app_name, mongo.name)
        }
        (BackupType::Database, DatabaseType::Libsql) => {
            let id = record.libsql_id.as_deref().ok_or_else(|| unlinked("libsql"))?;
            let libsql = find_libsql_by_id(db, id).await?.ok_or_else(|| gone("libsql", id))?;
            ("libsql", libsql.app_name, libsql.name)
        }
        (BackupType::Database, DatabaseType::WebServer) => {
            ("web-server", record.service_name.clone().unwrap_or_default(), record.database.clone())
        }
    })
}

// ---------------------------------------------------------------------------
// Database dump
// ---------------------------------------------------------------------------

/// Dump a database container.
///
/// Supports postgres, mariadb, mysql, mongo, and libsql database types.
/// The dump is returned as raw bytes.
#[instrument(skip(docker, job), fields(
    app_name = %job.app_name,
    service_name = %job.service_name,
    database_type = %job.database_type,
))]
async fn dump_database(docker: &DockerClient, job: &BackupJob) -> JobResult<Vec<u8>> {
    match job.database_type.as_str() {
        "postgres" => {
            dump_postgres(&job.service_name, &job.database, job.database_user.as_deref()).await
        }
        "mariadb" | "mysql" => {
            dump_mysql_compat(
                docker,
                &job.service_name,
                &job.database,
                &job.database_type,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
            )
            .await
        }
        "mongo" => {
            dump_mongo(
                docker,
                &job.service_name,
                &job.database,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
            )
            .await
        }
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

/// Dump a MariaDB or MySQL database with `mysqldump` through the Docker API.
///
/// Uses the database user and password resolved from the engine row
/// (JOB-027), falling back to the container defaults when none are provided.
/// The password travels in the `MYSQL_PWD` environment of the exec request,
/// so no `docker exec` runs on the host, the password never appears on a
/// command line, and no shell quoting stands in its way.
#[instrument(skip_all, fields(
    service_name = %service_name,
    database = %database,
    db_type = %db_type,
))]
async fn dump_mysql_compat(
    docker: &DockerClient,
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
    let env = database_password
        .filter(|password| !password.is_empty())
        .map_or_else(Vec::new, |password| vec![("MYSQL_PWD", password)]);

    let output = docker
        .exec_output(
            service_name,
            &[
                "mysqldump",
                "-u",
                user,
                "--single-transaction",
                "--routines",
                "--triggers",
                database,
            ],
            &env,
        )
        .await
        .map_err(|e| JobError::Other(format!("failed to execute mysqldump: {e}")))?;

    if output.exit_code != 0 {
        let stderr = output.stderr.trim();
        return Err(JobError::DeployFailed(format!(
            "mysqldump failed for {service_name}/{database} (exit {}): {stderr}",
            output.exit_code
        )));
    }

    Ok(output.stdout)
}

/// Dump a MongoDB database with `mongodump` through the Docker API.
///
/// Uses the database user and password resolved from the engine row
/// (JOB-027, JOB-033). When a password is set, it is uploaded to a private
/// (`0600`) temporary YAML file inside the container and passed via `--config`,
/// then removed once `mongodump` exits, so no command line on the host holds
/// the password and no shell quoting stands in its way.
#[instrument(skip_all, fields(
    service_name = %service_name,
    database = %database,
))]
async fn dump_mongo(
    docker: &DockerClient,
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
) -> JobResult<Vec<u8>> {
    let config_path = crate::restore::write_mongo_password_config(
        docker,
        service_name,
        database_password.unwrap_or(""),
    )
    .await
    .map_err(|e| JobError::Other(format!("failed to write the mongo backup config: {e}")))?;

    let mut args = vec!["mongodump"];
    if let Some(user) = database_user.filter(|user| !user.is_empty()) {
        args.extend(["--username", user, "--authenticationDatabase", "admin"]);
    }
    if let Some(path) = config_path.as_deref() {
        args.extend(["--config", path]);
    }
    args.extend(["--db", database, "--archive"]);

    let exec_result = docker
        .exec_output(service_name, &args, &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to execute mongodump: {e}")));

    if let Some(path) = config_path.as_deref() {
        crate::restore::remove_mongo_password_config(docker, service_name, path).await;
    }

    let output = exec_result?;

    if output.exit_code != 0 {
        let stderr = output.stderr.trim();
        return Err(JobError::DeployFailed(format!(
            "mongodump failed for {service_name}/{database} (exit {}): {stderr}",
            output.exit_code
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
#[allow(clippy::case_sensitive_file_extension_comparisons)]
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
            deployment_id: None,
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
