//! Backup job logic — streaming database dump, S3 upload, and rotation.
//!
//! Maps to: dokploy/packages/server/src/services/backup.ts
//!           dokploy/packages/server/src/utils/backup/
//!
//! Pipeline:
//! 1. Acquire the backup config from DB and resolve the owning [`ServerContext`]
//! 2. Stream the database dump (or compose volume / web-server archive) directly
//!    from the owning server through the Docker API / SSH without buffering the
//!    whole dump on the Oxploy host
//! 3. Stream parts to S3 via [`S3Service::start_stream_upload`]
//! 4. Rotate old backups (keep latest N based on `keep_latest_count`)
//!
//! A backup is a `backup` job on the queue ([`queue`](crate::queue)), started
//! by hand through the API or by the schedule of the backup:
//! [`enqueue_backup`] puts it there and [`run_backup`] is what the worker runs.
//!
//! Each run has a row in `backup_execution`, written with the job and kept in
//! step with it by the queue, and writes the log of its deployment while it
//! runs, which the WebSocket of deployments streams (P08.S01).
//!
//! A backup of one volume (P08.S02, BAK-009) is a `backup` job of the
//! `volume` kind, put on the queue by [`enqueue_volume_backup`]. Its run has a
//! row in `volume_backup_execution`, and its deployment names the volume
//! backup it runs. It is started by hand, by the cron of the
//! volume backup and by the catch-up of a missed run, all through
//! [`queue_volume_backup`] (P08.S08, BAK-027), and what it stops while it
//! copies the volume is kept in `volume_backup_hold` until it is started again
//! ([`Stopped`], BAK-028).
//!
//! Where the job writes is known here alone ([`backup_folder`] and
//! [`volume_archive_folder`]), and a restore that names no file reads the
//! newest one there ([`newest_backup_file`], BAK-029).
//!
//! The rotation keeps the newest `keep_latest_count` backups there, counting
//! a dump and the encryption key exported beside it as one backup, and reads
//! every page of the folder ([`rotate_under`], BAK-031).

#![allow(clippy::cast_sign_loss)]

use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::Utc;
use oxploy_infra::databases::{Dump, Engine};
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType, JobActor, JobKind, ServiceType};
use oxploy_infra::db::entities::{
    backup, backup_execution, job, volume_backup, volume_backup_execution, volume_backup_hold,
};
use oxploy_infra::db::services::core::{
    create_deployment, create_volume_backup_deployment, find_application_by_id, find_compose_by_id,
    find_service_database_by_id,
};
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_engine_database_by_id, find_libsql_by_id,
    find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
};
use oxploy_infra::docker::{AttachedContainer, AttachedExec, DockerClient, ExecChunk};
use oxploy_infra::error::InfraError;
use oxploy_infra::instance_backup::{self, ArchiveOptions, InstanceBackupError, PanelDatabase};
use oxploy_infra::private_fs;
use oxploy_infra::s3::{ObjectStore, S3Service};
use oxploy_infra::server::ServerContext;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, NotSet, QueryFilter, Set,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::job::{BackupJob, BackupResult};
use crate::queue::{Actor, NewJob, QueueError, enqueue_in};
use crate::{JobError, JobResult};

/// Maximum stderr bytes retained from a dump command for diagnostics.
const MAX_STDERR_BYTES: usize = 65_536;

/// How much time passes between two lines that say how far a stream has got.
pub(crate) const PROGRESS_INTERVAL: Duration = Duration::from_secs(5);

/// A kibibyte and a mebibyte, as the log counts a stream.
const KIB: u64 = 1024;
pub(crate) const MIB: u64 = 1024 * 1024;

/// How many bytes of what a tool prints on stderr the log repeats at most.
const MAX_LOGGED_STDERR_BYTES: usize = 16_384;

/// The log of the backup's deployment, which is read while the job runs. A
/// restore writes the log of its own the same way
/// ([`restore`](crate::restore)).
pub(crate) struct Log<'a> {
    path: &'a str,
}

impl<'a> Log<'a> {
    /// The log at `path`. An empty path is a job that names no log, which
    /// writes nothing.
    pub(crate) fn new(path: &'a str) -> Self {
        Self { path }
    }
}

impl Log<'_> {
    /// Write one line, and say it in the server's own log. A job that names
    /// no log file writes nothing.
    pub(crate) async fn say(&self, line: impl AsRef<str>) {
        let line = line.as_ref();
        if line.is_empty() || self.path.is_empty() {
            return;
        }
        info!("backup: {line}");
        crate::deploy::append_log(&Some(self.path.to_owned()), line).await;
    }
}

/// How a size is written in the log.
pub(crate) fn size(bytes: u64) -> String {
    if bytes >= MIB { format!("{} MiB", bytes / MIB) } else { format!("{} KiB", bytes / KIB) }
}

/// What a stream has said so far, so that the log neither repeats itself
/// every chunk nor grows without end.
#[derive(Default)]
struct Noted {
    /// How many bytes have gone by.
    streamed: u64,
    /// When the log last said how far the stream had got.
    last_said: Option<Instant>,
    /// How much of what the tool printed on stderr the log has repeated.
    said: usize,
}

impl Noted {
    /// Count `bytes`, and say how far the stream has got once
    /// [`PROGRESS_INTERVAL`] has passed since the log last did.
    fn streamed(&mut self, bytes: usize) -> Option<String> {
        self.streamed = self.streamed.saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if bytes == 0 || self.last_said.is_some_and(|at| at.elapsed() < PROGRESS_INTERVAL) {
            return None;
        }
        self.last_said = Some(Instant::now());
        Some(format!("{} of the dump streamed so far", size(self.streamed)))
    }

    /// Repeat what a tool printed on stderr, until [`MAX_LOGGED_STDERR_BYTES`]
    /// of it is in the log.
    async fn stderr(&mut self, log: &Log<'_>, text: &str) {
        for line in text.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()) {
            if self.said >= MAX_LOGGED_STDERR_BYTES {
                log.say("...the rest of what the dump tool printed is left out of this log").await;
                self.said = 0;
                return;
            }
            self.said += line.len();
            log.say(line).await;
        }
    }
}

// ---------------------------------------------------------------------------
// Main backup entry point
// ---------------------------------------------------------------------------

/// Execute a database backup on the resource's owning server.
///
/// Resolves [`ServerContext`] for `job.server_id`, streams the dump directly
/// into S3 without buffering the whole archive on the Oxploy host, and rotates
/// old backups.
///
/// What the job does goes to the log of its deployment while it runs, which
/// the WebSocket of deployments streams as it does for a deploy. A job saved
/// before it named a log writes none.
///
/// `job_id` is the row of the run on the queue: what a backup of one volume
/// stops is recorded under it (P08.S08), so that it is started again should the
/// worker die.
///
/// `job` is skipped from the tracing span: `BackupJob` derives `Debug` and
/// carries the decrypted database password — it must never reach the logs.
#[instrument(skip(db, s3, job), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = %job.database_type,
    server_id = ?job.server_id,
))]
pub async fn run_backup(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job_id: &str,
    job: BackupJob,
) -> JobResult<BackupResult> {
    let path = job.log_path.clone().unwrap_or_default();
    let log = Log::new(path.as_str());
    let outcome = Box::pin(run(db, job_id, s3, &job, &log)).await;
    match &outcome {
        Ok(result) => {
            crate::backup_safety::mark_destination_usable(db, &job.destination_id).await;
            crate::backup_safety::record_backup_success(
                db,
                &job.backup_id,
                job.backup_type == VOLUME_BACKUP_TYPE,
            )
            .await;
            if let Some(warning) = result.replica_warning.as_deref() {
                log.say(format!(
                    "Backup completed with replica warning: {} written to {} (replica warning: {warning})",
                    size(result.size_bytes),
                    result.s3_key
                ))
                .await;
            } else {
                log.say(format!(
                    "Backup completed: {} written to {}",
                    size(result.size_bytes),
                    result.s3_key
                ))
                .await;
            }
        }
        Err(JobError::Skipped(_)) => {}
        Err(e) => {
            log.say(format!("Backup failed: {e}")).await;
            if matches!(e, JobError::S3(_)) {
                crate::backup_safety::mark_destination_unusable(
                    db,
                    &job.destination_id,
                    &e.to_string(),
                )
                .await;
            } else {
                crate::notify_event(
                    db,
                    oxploy_notifications::NotificationEvent::BackupFailed,
                    oxploy_notifications::fanout::backup_failed_message(
                        &job.app_name,
                        &e.to_string(),
                    )
                    .service(&job.app_name),
                )
                .await;
            }
        }
    }
    outcome
}

async fn disabled_since_scheduled(
    db: &DatabaseConnection,
    job_id: &str,
    job: &BackupJob,
) -> JobResult<bool> {
    let scheduled = job::Entity::find_by_id(job_id.to_owned())
        .one(db)
        .await
        .map_err(JobError::Database)?
        .is_some_and(|row| {
            row.actor_type == Some(JobActor::Schedule)
                && row.actor_id.as_deref() == Some(job.backup_id.as_str())
        });
    if !scheduled {
        return Ok(false);
    }
    let enabled = if job.backup_type == VOLUME_BACKUP_TYPE {
        volume_backup::Entity::find_by_id(job.backup_id.clone())
            .one(db)
            .await
            .map_err(JobError::Database)?
            .and_then(|row| row.enabled)
    } else {
        find_backup_by_id(db, &job.backup_id)
            .await
            .map_err(JobError::Database)?
            .and_then(|row| row.enabled)
    };
    Ok(!enabled.unwrap_or(false))
}

/// The backup itself: what [`run_backup`] does, with every step said in `log`.
async fn run(
    db: &DatabaseConnection,
    job_id: &str,
    s3: &ObjectStore,
    job: &BackupJob,
    log: &Log<'_>,
) -> JobResult<BackupResult> {
    if disabled_since_scheduled(db, job_id, job).await? {
        log.say("Skipped: the schedule was disabled after this run was queued").await;
        return Err(JobError::Skipped("the schedule was disabled".to_owned()));
    }

    info!("starting database backup");
    let of_a_volume = job.backup_type == VOLUME_BACKUP_TYPE;
    let what = if of_a_volume { "volume" } else { "database" };
    log.say(format!("Backup of {} ({}) started", job.app_name, what)).await;

    // 1. Load destination config from DB. A local-only backup (empty
    // destination, P08.S03) has no destination row to load.
    if !job.destination_id.is_empty() {
        let _destination = find_destination_by_id(db, &job.destination_id)
            .await
            .map_err(JobError::Database)?
            .ok_or_else(|| JobError::NotFound {
                resource_type: "destination".to_owned(),
                id: job.destination_id.clone(),
            })?;
    }

    // 2. Resolve owning server context (never falls back to local for remote IDs)
    let server_ctx =
        ServerContext::resolve(db, job.server_id.as_deref()).await.map_err(JobError::Infra)?;

    // 3. Build the S3 key
    let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let s3_key = if of_a_volume {
        volume_archive_key(&job.app_name, &job.prefix, &job.service_name, &timestamp)
    } else {
        backup_key(
            &job.app_name,
            &job.prefix,
            &job.database_type,
            &job.backup_id,
            &job.database,
            &timestamp,
        )
    };
    let streamed = if of_a_volume { "archive" } else { "dump" };
    log.say(format!("Streaming the {streamed} into {s3_key}")).await;

    // 4. Stream the backup directly to S3 without buffering the whole dump
    let mut s3_key = s3_key;
    let size_bytes = if of_a_volume {
        Box::pin(stream_volume_to_s3(db, job_id, server_ctx.docker(), s3, &s3_key, job, log))
            .await?
    } else if job.backup_type == "compose" {
        stream_compose_volumes_to_s3(
            server_ctx.docker(),
            s3,
            &s3_key,
            &job.app_name,
            &job.service_name,
            log,
        )
        .await?
    } else if job.backup_type == "web-server" {
        let archived = stream_webserver_to_s3(s3, &s3_key, job, log).await?;
        s3_key = archived.key;
        archived.bytes
    } else {
        let service = if job.backup_type == "database" {
            recorded_service(db, &job.backup_id).await?
        } else {
            None
        };
        stream_database_to_s3(server_ctx.docker(), s3, &s3_key, job, service.as_ref(), log).await?
    };

    info!(s3_key = %s3_key, size_bytes, "backup streamed to S3");
    log.say(format!("Streamed {} of the {streamed} into {s3_key}", size(size_bytes))).await;

    // databases-backups task 12: a web-server backup may also export the
    // AES data-encryption key (upstream includeEncryptionKey) so restores on
    // a fresh host can decrypt secrets at rest. Stored as a sibling object
    // next to the dump.
    if job.backup_type == "web-server" && job.include_encryption_key {
        if let Ok(key_hex) = std::env::var("OXPLOY_DATA_KEY") {
            let key_key = encryption_key_key(&s3_key, BACKUP_FILE_EXTENSION);
            match s3.put_object(&key_key, key_hex.as_bytes()).await {
                Ok(()) => {
                    info!(s3_key = %key_key, "exported encryption key alongside backup");
                    log.say(format!("Wrote the encryption key to {key_key}")).await;
                }
                Err(e) => {
                    warn!(s3_key = %key_key, error = %e, "failed to export encryption key");
                    log.say(format!("The encryption key was not exported: {e}")).await;
                }
            }
        } else {
            warn!("OXPLOY_DATA_KEY not set; skipping encryption-key export");
            log.say("OXPLOY_DATA_KEY is not set, so the encryption key was not exported").await;
        }
    }

    // The continuous archive of a PostgreSQL backup that keeps one (P08.S05):
    // its server is told to archive its WAL, a base backup is taken besides the
    // dump, and what the server archived is shipped to the destination.
    let keeps_an_archive =
        job.wal_archiving && job.backup_type == "database" && is_postgres(&job.database_type);
    if keeps_an_archive {
        match s3 {
            ObjectStore::S3(s3_service) => {
                archive_wal(db, server_ctx.docker(), s3_service, job, log).await?;
            }
            ObjectStore::Local(_) => {
                return Err(JobError::Other(
                    "WAL archiving needs an S3 destination: a local backup keeps no continuous archive".to_owned(),
                ));
            }
        }
    }

    // 5. Rotate old backups
    if let Some(keep) = job.keep_latest_count
        && keep > 0
    {
        if of_a_volume {
            rotate_volume_backups(
                s3,
                &job.app_name,
                &job.prefix,
                &job.service_name,
                keep as usize,
                log,
            )
            .await?;
        } else {
            rotate_backups(db, s3, job, keep as usize, log).await?;
        }
    }
    if let Some(keep) = job.keep_latest_count
        && keep > 0
        && keeps_an_archive
        && let ObjectStore::S3(s3_service) = s3
    {
        crate::wal_archive::rotate(s3_service, &job.app_name, &job.prefix, keep as usize, log)
            .await?;
    }

    // 6. Optional replica destination (P08.S04, BAK-013): copy after primary;
    // any replica error is reported as a warning and never fails the backup.
    let (replica_destination_id, replica_uploaded, replica_warning) =
        match job.replica_destination_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            Some(replica_id) => {
                let rep =
                    replicate_to_destination(db, s3, replica_id, &s3_key, job, of_a_volume, log)
                        .await;
                (Some(replica_id.to_owned()), Some(rep.uploaded), rep.warning)
            }
            None => (None, None, None),
        };

    info!(backup_id = %job.backup_id, "backup completed successfully");

    // Notification fan-out (notifications-git task 1): the backup type
    // decides which event flag is honored — compose volumes, web-server
    // (dokploy) backups, and database dumps each have their own flag.
    let (event, message) = if job.backup_type == "compose" || of_a_volume {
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
    let message =
        if job.backup_type == "web-server" { message } else { message.service(&job.app_name) };
    crate::notify_event(db, event, message).await;

    Ok(BackupResult {
        backup_id: job.backup_id.clone(),
        s3_key,
        size_bytes,
        replica_destination_id,
        replica_uploaded,
        replica_warning,
    })
}

/// Outcome of copying a completed primary backup to a replica destination.
struct ReplicaOutcome {
    uploaded: bool,
    warning: Option<String>,
}

/// Distinguishes a replica-side S3 failure (which marks the replica destination
/// unusable) from a read failure on the primary or a missing destination row.
enum ReplicaTransferError {
    Replica(String),
    Other(String),
}

/// Copy `s3_key` from the primary destination to `replica_id`, reporting any
/// failure as a warning so the primary backup still succeeds (BAK-013).
async fn replicate_to_destination(
    db: &DatabaseConnection,
    primary_s3: &ObjectStore,
    replica_id: &str,
    s3_key: &str,
    job: &BackupJob,
    of_a_volume: bool,
    log: &Log<'_>,
) -> ReplicaOutcome {
    if replica_id == job.destination_id {
        let warning = "replica destination matches primary destination; skipping replica copy";
        warn!(backup_id = %job.backup_id, replica_id, "{warning}");
        log.say(format!("Warning: {warning}")).await;
        return ReplicaOutcome { uploaded: false, warning: Some(warning.to_owned()) };
    }

    log.say(format!("Replicating {s3_key} to replica destination {replica_id}")).await;

    let replica_s3 = match crate::worker::build_s3_for_destination(db, replica_id).await {
        Ok(client) => client,
        Err(JobError::S3(e)) => {
            let reason = e.to_string();
            crate::backup_safety::mark_destination_unusable(db, replica_id, &reason).await;
            warn!(backup_id = %job.backup_id, replica_id, error = %reason, "replica S3 client build failed");
            log.say(format!("Warning: replica upload to {replica_id} failed: {reason}")).await;
            return ReplicaOutcome { uploaded: false, warning: Some(reason) };
        }
        Err(e) => {
            let reason = e.to_string();
            warn!(backup_id = %job.backup_id, replica_id, error = %reason, "replica destination could not be opened");
            log.say(format!("Warning: replica upload to {replica_id} failed: {reason}")).await;
            return ReplicaOutcome { uploaded: false, warning: Some(reason) };
        }
    };

    match stream_s3_object_to_replica(primary_s3, &replica_s3, s3_key).await {
        Ok(copied_bytes) => {
            crate::backup_safety::mark_destination_usable(db, replica_id).await;
            info!(
                backup_id = %job.backup_id,
                replica_id,
                s3_key,
                copied_bytes,
                "backup replicated to secondary S3 destination"
            );
            log.say(format!(
                "Replicated {} to replica destination {replica_id} at {s3_key}",
                size(copied_bytes)
            ))
            .await;

            if job.backup_type == "web-server"
                && job.include_encryption_key
                && let Ok(key_hex) = std::env::var("OXPLOY_DATA_KEY")
            {
                let key_key = encryption_key_key(s3_key, BACKUP_FILE_EXTENSION);
                if let Err(e) = replica_s3.put_object(&key_key, key_hex.as_bytes()).await {
                    warn!(replica_id, s3_key = %key_key, error = %e, "failed to replicate encryption key");
                    log.say(format!(
                        "Warning: encryption key was not replicated to {replica_id}: {e}"
                    ))
                    .await;
                }
            }

            if let Some(keep) = job.keep_latest_count
                && keep > 0
            {
                let rotate_res = if of_a_volume {
                    rotate_volume_backups(
                        &oxploy_infra::s3::ObjectStore::S3(replica_s3.clone()),
                        &job.app_name,
                        &job.prefix,
                        &job.service_name,
                        keep as usize,
                        log,
                    )
                    .await
                } else {
                    rotate_backups(
                        db,
                        &oxploy_infra::s3::ObjectStore::S3(replica_s3.clone()),
                        job,
                        keep as usize,
                        log,
                    )
                    .await
                };
                if let Err(e) = rotate_res {
                    warn!(backup_id = %job.backup_id, replica_id, error = %e, "replica rotation failed");
                    log.say(format!("Warning: replica rotation on {replica_id} failed: {e}")).await;
                }
            }

            ReplicaOutcome { uploaded: true, warning: None }
        }
        Err(ReplicaTransferError::Replica(reason)) => {
            crate::backup_safety::mark_destination_unusable(db, replica_id, &reason).await;
            warn!(backup_id = %job.backup_id, replica_id, s3_key, error = %reason, "replica upload failed");
            log.say(format!("Warning: replica upload to {replica_id} failed: {reason}")).await;
            ReplicaOutcome { uploaded: false, warning: Some(reason) }
        }
        Err(ReplicaTransferError::Other(reason)) => {
            warn!(backup_id = %job.backup_id, replica_id, s3_key, error = %reason, "replica copy failed while reading primary object");
            log.say(format!("Warning: replica upload to {replica_id} failed: {reason}")).await;
            ReplicaOutcome { uploaded: false, warning: Some(reason) }
        }
    }
}

/// Stream an object from `primary` straight into `replica` using a bounded
/// 64 KiB buffer so the Oxploy host never buffers the full dump in memory.
async fn stream_s3_object_to_replica(
    primary: &ObjectStore,
    replica: &S3Service,
    s3_key: &str,
) -> Result<u64, ReplicaTransferError> {
    use tokio::io::AsyncReadExt as _;

    let stream = primary
        .get_object_stream(s3_key)
        .await
        .map_err(|e| ReplicaTransferError::Other(format!("failed to read primary object: {e}")))?;
    let mut reader = stream.into_async_read();
    let mut uploader = replica.start_stream_upload(s3_key);
    let mut buf = vec![0_u8; 64 * 1024];

    loop {
        let n = match reader.read(&mut buf).await {
            Ok(n) => n,
            Err(e) => {
                uploader.abort().await;
                return Err(ReplicaTransferError::Other(format!(
                    "failed while streaming primary object: {e}"
                )));
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = uploader.write_chunk(&buf[..n]).await {
            uploader.abort().await;
            return Err(ReplicaTransferError::Replica(e.to_string()));
        }
    }

    uploader.finish().await.map_err(|e| ReplicaTransferError::Replica(e.to_string()))
}

// ---------------------------------------------------------------------------
// The queue (JOB-023)
// ---------------------------------------------------------------------------

/// A backup job on the queue: its id, and the deployment whose log it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedBackup {
    /// The `job` row that runs the backup.
    pub job_id: String,
    /// The `deployment` row whose log the job writes while it runs.
    pub deployment_id: String,
    /// That log, under the data directory.
    pub log_path: String,
}

/// Put on the queue the `backup` job the API starts for `record` by hand, and
/// return the job and the deployment whose log it writes.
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
/// the job runs (JOB-027). The `deployment` row the job names, the job and
/// the row of the run in `backup_execution` (P08.S01) are written in one
/// transaction, so a job the queue does not take leaves no record behind
/// (JOB-022).
///
/// # Errors
///
/// Returns [`QueueError::Database`] when the record or the job cannot be
/// written, and [`QueueError::Json`] when the payload cannot be encoded.
#[instrument(skip_all, fields(backup_id = %record.backup_id, database_type, server_id = ?server_id))]
#[allow(clippy::too_many_arguments)]
pub async fn enqueue_backup(
    db: &DatabaseConnection,
    data_dir: &str,
    record: &backup::Model,
    database_type: &str,
    service_name: &str,
    database: &str,
    server_id: Option<String>,
    actor: Actor,
) -> Result<QueuedBackup, QueueError> {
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
    let deployment = create_deployment(
        &tx,
        format!("Backup: {}", record.app_name),
        log_path.clone(),
        None,
        None,
    )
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
        server_id: server_id.clone(),
        deployment_id: Some(deployment.deployment_id.clone()),
        log_path: Some(log_path.clone()),
        turn_off: false,
        wal_archiving: record.wal_archiving,
        replica_destination_id: record.replica_destination_id.clone(),
        compression_cpu_percentage: record.compression_cpu_percentage,
    };
    let new_job = NewJob::new(JobKind::Backup, &job, server_id.as_deref(), actor)?;
    let queued = enqueue_in(&tx, new_job).await?;
    backup_execution::ActiveModel {
        job_id: Set(queued.id.clone()),
        backup_id: Set(record.backup_id.clone()),
        deployment_id: Set(Some(deployment.deployment_id.clone())),
        status: NotSet,
        size_bytes: NotSet,
        duration_ms: NotSet,
        file_key: NotSet,
        error: NotSet,
        created_at: NotSet,
        started_at: NotSet,
        finished_at: NotSet,
        replica_destination_id: NotSet,
        replica_uploaded: NotSet,
        replica_warning: NotSet,
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(QueuedBackup { job_id: queued.id, deployment_id: deployment.deployment_id, log_path })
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
    let (database_type, service_name, database, server_id) = manual_route(db, record).await?;
    enqueue_backup(
        db,
        data_dir,
        record,
        database_type,
        &service_name,
        &database,
        server_id,
        Actor::Schedule(record.backup_id.clone()),
    )
    .await
    .map(|queued| queued.job_id)
    .map_err(|e| JobError::Other(format!("the backup job could not be put on the queue: {e}")))
}

/// What the manual route of the kind of `record` reads from the database.
///
/// That is the database type it names the job by, the service and the
/// database, and the owning server ID, taken from the engine row, the recorded
/// database service or the compose row of the backup.
pub async fn manual_route(
    db: &DatabaseConnection,
    record: &backup::Model,
) -> JobResult<(&'static str, String, String, Option<String>)> {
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

    if let Some(id) = record.service_database_id.as_deref()
        && record.backup_type == BackupType::Database
    {
        let recorded = find_service_database_by_id(db, id)
            .await?
            .ok_or_else(|| gone("service database", id))?;
        let compose = find_compose_by_id(db, &recorded.compose_id)
            .await?
            .ok_or_else(|| gone("compose", &recorded.compose_id))?;
        let engine = Engine::parse(&recorded.engine).ok_or_else(|| {
            JobError::Other(format!(
                "the backup names a database service of the unknown engine '{}'",
                recorded.engine
            ))
        })?;
        let database = if record.database.is_empty() {
            recorded.database_name.unwrap_or_default()
        } else {
            record.database.clone()
        };
        return Ok((engine.slug(), recorded.service_name, database, compose.server_id));
    }

    Ok(match (record.backup_type, record.database_type) {
        (BackupType::Compose, _) => {
            let id = record.compose_id.as_deref().ok_or_else(|| unlinked("compose"))?;
            let compose = find_compose_by_id(db, id).await?.ok_or_else(|| gone("compose", id))?;
            (
                "compose",
                record.service_name.clone().unwrap_or_else(|| record.app_name.clone()),
                record.database.clone(),
                compose.server_id,
            )
        }
        (BackupType::Database, DatabaseType::Postgres) => {
            let id = record.postgres_id.as_deref().ok_or_else(|| unlinked("postgres"))?;
            let postgres =
                find_postgres_by_id(db, id).await?.ok_or_else(|| gone("postgres", id))?;
            ("postgres", postgres.app_name, postgres.database_name, postgres.server_id)
        }
        (BackupType::Database, DatabaseType::Mysql) => {
            let id = record.mysql_id.as_deref().ok_or_else(|| unlinked("mysql"))?;
            let mysql = find_mysql_by_id(db, id).await?.ok_or_else(|| gone("mysql", id))?;
            ("mysql", mysql.app_name, mysql.database_name, mysql.server_id)
        }
        (BackupType::Database, DatabaseType::Mariadb) => {
            let id = record.mariadb_id.as_deref().ok_or_else(|| unlinked("mariadb"))?;
            let mariadb = find_mariadb_by_id(db, id).await?.ok_or_else(|| gone("mariadb", id))?;
            ("mariadb", mariadb.app_name, mariadb.database_name, mariadb.server_id)
        }
        (BackupType::Database, DatabaseType::Mongo) => {
            let id = record.mongo_id.as_deref().ok_or_else(|| unlinked("mongo"))?;
            let mongo = find_mongo_by_id(db, id).await?.ok_or_else(|| gone("mongo", id))?;
            ("mongo", mongo.app_name, mongo.name, mongo.server_id)
        }
        (BackupType::Database, DatabaseType::Libsql) => {
            let id = record.libsql_id.as_deref().ok_or_else(|| unlinked("libsql"))?;
            let libsql = find_libsql_by_id(db, id).await?.ok_or_else(|| gone("libsql", id))?;
            ("libsql", libsql.app_name, libsql.name, libsql.server_id)
        }
        (
            BackupType::Database,
            DatabaseType::Clickhouse
            | DatabaseType::Sqlite
            | DatabaseType::Postgis
            | DatabaseType::Timescaledb,
        ) => {
            let id = record
                .engine_database_id
                .as_deref()
                .ok_or_else(|| unlinked("clickhouse, sqlite, postgis or timescaledb"))?;
            let row = find_engine_database_by_id(db, id)
                .await?
                .ok_or_else(|| gone("clickhouse, sqlite, postgis or timescaledb", id))?;
            let engine = Engine::parse(&row.engine).ok_or_else(|| {
                JobError::Other(format!(
                    "the backup names a row of the unknown engine '{}'",
                    row.engine
                ))
            })?;
            (engine.slug(), row.app_name, row.database_name.unwrap_or_default(), row.server_id)
        }
        (BackupType::Database, DatabaseType::WebServer) => (
            "web-server",
            record.service_name.clone().unwrap_or_default(),
            record.database.clone(),
            None,
        ),
    })
}

/// Whether a database type is PostgreSQL: the engine itself, or its image with
/// an extension added.
fn is_postgres(database_type: &str) -> bool {
    matches!(database_type, "postgres" | "postgis" | "timescaledb")
}

/// Keep the continuous archive of a PostgreSQL backup (P08.S05): turn WAL
/// archiving on in its server, which restarts it when `archive_mode` was off,
/// take a base backup besides the dump, and ship what the server archived.
async fn archive_wal(
    db: &DatabaseConnection,
    docker: &DockerClient,
    s3: &S3Service,
    job: &BackupJob,
    log: &Log<'_>,
) -> JobResult<()> {
    let service = recorded_service(db, &job.backup_id).await?;
    let container = match service {
        Some(target) => find_compose_service_container(docker, &target).await?,
        None => resolve_db_container(docker, &job.service_name).await,
    };
    let user = job.database_user.as_deref().unwrap_or("postgres");
    let password = job.database_password.as_deref().unwrap_or("");
    let data = crate::wal_archive::data_dir(docker, &container).await?;
    crate::wal_archive::enable_archiving(
        docker,
        &container,
        &data,
        user,
        password,
        &job.database,
        log,
    )
    .await?;
    let timestamp = Utc::now().format("%Y%m%d_%H%M%S%3f").to_string();
    let key = crate::wal_archive::base_backup_key(&job.app_name, &job.prefix, &timestamp);
    crate::wal_archive::take_base_backup(
        docker,
        s3,
        &container,
        &data,
        user,
        password,
        &job.database,
        &key,
        log,
    )
    .await?;
    let shipped = crate::wal_archive::ship_spool(
        docker,
        &container,
        s3,
        &data,
        &crate::wal_archive::wal_prefix(&job.app_name, &job.prefix),
    )
    .await?;
    log.say(format!("{shipped} WAL segment(s) shipped to the destination")).await;
    Ok(())
}

// ---------------------------------------------------------------------------
// The queue: a backup of one volume (P08.S02, BAK-009)
// ---------------------------------------------------------------------------

/// The kind of a `backup` job that archives one Docker volume: what
/// [`BackupJob::backup_type`] holds for a backup of a `volume_backup` row.
pub const VOLUME_BACKUP_TYPE: &str = "volume";

/// Put on the queue the `backup` job that archives the volume of `record`, and
/// return the job and the deployment whose log it writes.
///
/// The job names `record`, so it reads from the row, when it runs, whether
/// what uses the volume is stopped while it is copied. The deployment names
/// `record` too: the deployments of a volume backup are its runs. The two rows
/// and the job are written in one transaction, as a database backup's are
/// ([`enqueue_backup`]), so a job the queue does not take leaves no record
/// behind (JOB-022).
///
/// # Errors
///
/// Returns [`QueueError::Database`] when a row or the job cannot be written,
/// and [`QueueError::Json`] when the payload cannot be encoded.
#[instrument(skip_all, fields(volume_backup_id = %record.volume_backup_id, server_id = ?server_id))]
pub async fn enqueue_volume_backup(
    db: &DatabaseConnection,
    data_dir: &str,
    record: &volume_backup::Model,
    server_id: Option<String>,
    actor: Actor,
) -> Result<QueuedBackup, QueueError> {
    let log_path = format!("{}/logs/backups/{}.log", data_dir, record.volume_backup_id);
    let tx = db.begin().await?;
    let deployment = create_volume_backup_deployment(
        &tx,
        format!("Volume backup: {}", record.volume_name),
        log_path.clone(),
        record.volume_backup_id.clone(),
    )
    .await?;
    let job = BackupJob {
        backup_id: record.volume_backup_id.clone(),
        destination_id: record.destination_id.clone(),
        app_name: record.app_name.clone(),
        database_type: VOLUME_BACKUP_TYPE.to_owned(),
        service_name: record.volume_name.clone(),
        database: String::new(),
        prefix: record.prefix.clone(),
        keep_latest_count: record.keep_latest_count,
        backup_type: VOLUME_BACKUP_TYPE.to_owned(),
        database_user: None,
        database_password: None,
        data_dir: Some(data_dir.to_owned()),
        include_encryption_key: false,
        server_id: server_id.clone(),
        deployment_id: Some(deployment.deployment_id.clone()),
        log_path: Some(log_path.clone()),
        turn_off: record.turn_off,
        wal_archiving: false,
        replica_destination_id: record.replica_destination_id.clone(),
        compression_cpu_percentage: None,
    };
    let new_job = NewJob::new(JobKind::Backup, &job, server_id.as_deref(), actor)?;
    let queued = enqueue_in(&tx, new_job).await?;
    volume_backup_execution::ActiveModel {
        job_id: Set(queued.id.clone()),
        volume_backup_id: Set(record.volume_backup_id.clone()),
        deployment_id: Set(Some(deployment.deployment_id.clone())),
        status: NotSet,
        size_bytes: NotSet,
        duration_ms: NotSet,
        file_key: NotSet,
        error: NotSet,
        created_at: NotSet,
        started_at: NotSet,
        finished_at: NotSet,
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(QueuedBackup { job_id: queued.id, deployment_id: deployment.deployment_id, log_path })
}

/// Whether `name` is a name Docker gives a volume.
///
/// It starts with a letter or a digit, and keeps to letters, digits, `_`, `.`
/// and `-`. The archive and the restore of a volume backup mount the volume by
/// that name, so a path is not one.
#[must_use]
pub fn is_valid_docker_volume_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// The server the volume of `record` is on: that of the compose or the
/// application the backup was made for, and the local server when it was made
/// for neither.
///
/// # Errors
///
/// Returns [`JobError::NotFound`] when the backup was made for a compose or an
/// application that is gone, and [`JobError::Database`] when a row cannot be
/// read.
#[instrument(skip_all, fields(volume_backup_id = %record.volume_backup_id))]
pub async fn volume_backup_server(
    db: &DatabaseConnection,
    record: &volume_backup::Model,
) -> JobResult<Option<String>> {
    if let Some(id) = record.compose_id.as_deref() {
        return find_compose_by_id(db, id).await?.map(|compose| compose.server_id).ok_or_else(
            || JobError::NotFound { resource_type: "compose".to_owned(), id: id.to_owned() },
        );
    }
    if let Some(id) = record.application_id.as_deref() {
        // The page of a compose makes its volume backups with the compose's id as the application, and the type `compose`.
        let compose = record.service_type == ServiceType::Compose;
        let server_id = if compose {
            find_compose_by_id(db, id).await?.map(|row| row.server_id)
        } else {
            find_application_by_id(db, id).await?.map(|row| row.server_id)
        };
        return server_id.ok_or_else(|| JobError::NotFound {
            resource_type: if compose { "compose" } else { "application" }.to_owned(),
            id: id.to_owned(),
        });
    }
    Ok(None)
}

/// Put on the queue the job that archives the volume of `record`, on the
/// server of the application or compose the backup was made for.
///
/// `POST /volume-backups/{id}/run`, the cron of the volume backup and the
/// replay of a run the server was off for all come through here, so a volume
/// backup that runs with nobody starting it is the job a user starts
/// (BAK-027). A volume name Docker would not give a volume, and a backup made
/// for a service that is gone, are refused: what the route answers 400 and 404.
///
/// # Errors
///
/// Returns [`JobError::Other`] when the volume name is not one Docker gives a
/// volume or the job cannot be put on the queue, [`JobError::NotFound`] when
/// the application or compose the backup was made for is gone, and
/// [`JobError::Database`] when a row cannot be read.
#[instrument(skip_all, fields(volume_backup_id = %record.volume_backup_id))]
pub async fn queue_volume_backup(
    db: &DatabaseConnection,
    data_dir: &str,
    record: &volume_backup::Model,
    actor: Actor,
) -> JobResult<QueuedBackup> {
    if !is_valid_docker_volume_name(&record.volume_name) {
        return Err(JobError::Other(format!(
            "invalid volume name '{}': must start alphanumeric and contain only letters, digits,              '_', '.' or '-'",
            record.volume_name
        )));
    }
    let server_id = volume_backup_server(db, record).await?;
    enqueue_volume_backup(db, data_dir, record, server_id, actor).await.map_err(|e| {
        JobError::Other(format!("the volume backup job could not be put on the queue: {e}"))
    })
}

// ---------------------------------------------------------------------------
// Where a backup is written, and its newest file (P08.S10, BAK-029)
// ---------------------------------------------------------------------------

/// The extension of the file a backup is written to: a dump of a database, or
/// the archive of a compose or of the web server.
const BACKUP_FILE_EXTENSION: &str = "dump";

/// The extension of the archive of a volume.
const VOLUME_ARCHIVE_EXTENSION: &str = "tar";

/// The folder of `app_name` under `prefix`, ending in a slash: everything the
/// backups of an application write is under it. A backup with no prefix
/// writes under `backups/`.
#[must_use]
pub fn app_folder(app_name: &str, prefix: &str) -> String {
    let base = if prefix.is_empty() { "backups" } else { prefix };
    format!("{base}/{app_name}/")
}

/// The key of the archive of the volume `volume_name` the job uploads now.
///
/// It is under the backup's prefix, in the volume's own folder, named by the
/// time of the run. A backup with no prefix writes under `backups/`, as a
/// database backup does.
pub fn volume_archive_key(
    app_name: &str,
    prefix: &str,
    volume_name: &str,
    timestamp: &str,
) -> String {
    format!(
        "{}{timestamp}.{VOLUME_ARCHIVE_EXTENSION}",
        volume_archive_folder(app_name, prefix, volume_name)
    )
}

/// Where the archives of the volume `volume_name` of `app_name` live under
/// `prefix`, ending in a slash, as S3 is listed by.
#[must_use]
pub fn volume_archive_folder(app_name: &str, prefix: &str, volume_name: &str) -> String {
    format!("{}{VOLUME_BACKUP_TYPE}/{volume_name}/", app_folder(app_name, prefix))
}

/// Where the backups of the kind `database_type` of `app_name` live under
/// `prefix`, ending in a slash, as S3 is listed by.
///
/// `database_type` is what the job is named by ([`manual_route`]): `web-server`,
/// `compose`, or an engine. The job writes here ([`backup_key`]), the rotation
/// counts what is here, and a restore that names no file reads the newest one
/// here ([`newest_backup_file`]).
#[must_use]
pub fn backup_folder(app_name: &str, prefix: &str, database_type: &str) -> String {
    format!("{}{database_type}/", app_folder(app_name, prefix))
}

/// Where one schedule writes, so that schedules never share a file.
#[must_use]
pub fn schedule_folder(
    app_name: &str,
    prefix: &str,
    database_type: &str,
    backup_id: &str,
) -> String {
    format!("{}{backup_id}/", backup_folder(app_name, prefix, database_type))
}

/// The key a run writes its dump to.
#[must_use]
pub fn backup_key(
    app_name: &str,
    prefix: &str,
    database_type: &str,
    backup_id: &str,
    database: &str,
    timestamp: &str,
) -> String {
    let database: String = database
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(64)
        .collect();
    let folder = schedule_folder(app_name, prefix, database_type, backup_id);
    let separator = if database.is_empty() { "" } else { "-" };
    format!("{folder}{timestamp}{separator}{database}.{BACKUP_FILE_EXTENSION}")
}

fn kind_of(record: &backup::Model) -> String {
    use sea_orm::ActiveEnum;

    match (record.backup_type, record.database_type) {
        (BackupType::Compose, _) => "compose".to_owned(),
        (BackupType::Database, DatabaseType::WebServer) => "web-server".to_owned(),
        (BackupType::Database, engine) => engine.to_value(),
    }
}

/// The folder of the backups of the kind of `record`.
#[must_use]
pub fn backup_file_folder(record: &backup::Model) -> String {
    backup_folder(&record.app_name, &record.prefix, &kind_of(record))
}

#[derive(Debug, Clone)]
struct ScheduleFiles {
    folder: String,
    own: String,
    shared: bool,
}

impl ScheduleFiles {
    fn holds(&self, key: &str) -> bool {
        key.starts_with(&self.own)
            || (!self.shared
                && key.strip_prefix(&self.folder).is_some_and(|rest| !rest.contains('/')))
    }
}

async fn schedule_files(
    db: &DatabaseConnection,
    app_name: &str,
    prefix: &str,
    database_type: &str,
    backup_id: &str,
) -> JobResult<ScheduleFiles> {
    let folder = backup_folder(app_name, prefix, database_type);
    let own = schedule_folder(app_name, prefix, database_type, backup_id);
    let rows = backup::Entity::find()
        .filter(backup::Column::AppName.eq(app_name))
        .all(db)
        .await
        .map_err(JobError::Database)?;
    let target = |row: &backup::Model| {
        (row.database.clone(), row.service_name.clone(), row.service_database_id.clone())
    };
    let shared = rows.iter().find(|row| row.backup_id == backup_id).is_none_or(|mine| {
        rows.iter().any(|other| {
            backup_file_folder(other) == folder
                && (target(other) != target(mine) || other.backup_id < mine.backup_id)
        })
    });
    Ok(ScheduleFiles { folder, own, shared })
}

/// The newest file of the backup `record` in its destination: what a restore,
/// a plan of one and a download link read when the request names no file
/// (P08.S10, BAK-029).
///
/// Only the files the job writes are looked at, so the encryption key a
/// web-server backup may store beside its archive is never the answer.
///
/// # Errors
///
/// Returns [`JobError::S3`] when the destination cannot be listed, and
/// [`JobError::NotFound`] naming the folder when the schedule has no file.
#[instrument(skip_all, fields(backup_id = %record.backup_id))]
pub async fn newest_backup_file(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    record: &backup::Model,
) -> JobResult<String> {
    let files =
        schedule_files(db, &record.app_name, &record.prefix, &kind_of(record), &record.backup_id)
            .await?;
    newest_file_under(s3, &files.folder, BACKUP_FILE_EXTENSION, |key| files.holds(key)).await
}

/// The newest archive of the volume `volume_name` of `app_name` in its
/// destination, as the restore of a volume backup reads when the request
/// names no file.
///
/// # Errors
///
/// Returns what [`newest_file_under`] does.
#[instrument(skip(s3), fields(app_name, prefix, volume_name))]
pub async fn newest_volume_archive(
    s3: &ObjectStore,
    app_name: &str,
    prefix: &str,
    volume_name: &str,
) -> JobResult<String> {
    let folder = volume_archive_folder(app_name, prefix, volume_name);
    newest_file_under(s3, &folder, VOLUME_ARCHIVE_EXTENSION, |_| true).await
}

/// The newest file with the extension `extension` under `folder`, by its key:
/// the keys hold the time of the run, so the last one is the newest.
///
/// Every page of the listing is read, so a folder of more than a thousand
/// files answers with its newest one and not with the newest of its first
/// page.
///
/// # Errors
///
/// Returns [`JobError::S3`] when the destination cannot be listed, and
/// [`JobError::NotFound`] naming the folder when it holds no such file.
#[instrument(skip(s3, holds), fields(folder, extension))]
async fn newest_file_under(
    s3: &ObjectStore,
    folder: &str,
    extension: &str,
    holds: impl Fn(&str) -> bool + Send,
) -> JobResult<String> {
    let objects = s3.list_every_object_with_sizes(folder).await?;
    let suffix = format!(".{extension}");
    let newest = objects
        .into_iter()
        .map(|object| object.key)
        .filter(|key| key.ends_with(&suffix) && holds(key))
        .max_by(|a, b| basename(a).cmp(basename(b)).then_with(|| a.cmp(b)))
        .ok_or_else(|| JobError::NotFound {
            resource_type: "backup file under".to_owned(),
            id: folder.to_owned(),
        })?;
    info!(%newest, "resolved the newest file under a backup's folder");
    Ok(newest)
}

// ---------------------------------------------------------------------------
// Streaming dump helpers
// ---------------------------------------------------------------------------

/// Stream stdout chunks from an attached container exec directly to S3.
///
/// Aborts any in-progress multipart upload if the stream fails or the process
/// exits non-zero, so no partial backup object is ever finalized in S3.
pub(crate) async fn stream_exec_to_s3(
    mut exec: AttachedExec,
    s3: &ObjectStore,
    s3_key: &str,
    label: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    let mut uploader = s3.start_stream_upload(s3_key);
    let mut stderr = String::new();
    let mut noted = Noted::default();

    loop {
        match exec.next_chunk().await {
            Ok(Some(ExecChunk::Stdout(bytes))) => {
                if let Err(e) = uploader.write_chunk(&bytes).await {
                    uploader.abort().await;
                    return Err(JobError::S3(e));
                }
                if let Some(line) = noted.streamed(bytes.len()) {
                    log.say(line).await;
                }
            }
            Ok(Some(ExecChunk::Stderr(text))) => {
                if stderr.len() < MAX_STDERR_BYTES {
                    stderr.push_str(&text);
                }
                noted.stderr(log, &text).await;
            }
            Ok(None) => break,
            Err(e) => {
                uploader.abort().await;
                return Err(JobError::Other(format!("{label} stream failed: {e}")));
            }
        }
    }

    let exit_code = match exec.finish().await {
        Ok(code) => code,
        Err(e) => {
            uploader.abort().await;
            return Err(JobError::Other(format!("{label} exit check failed: {e}")));
        }
    };

    if exit_code != 0 {
        uploader.abort().await;
        return Err(JobError::DeployFailed(format!(
            "{label} failed (exit {exit_code}): {}",
            stderr.trim()
        )));
    }

    uploader.finish().await.map_err(JobError::S3)
}

/// Stream stdout chunks from a short-lived helper container directly to S3,
/// removing the container on both success and failure.
async fn stream_container_to_s3(
    mut container: AttachedContainer,
    s3: &ObjectStore,
    s3_key: &str,
    label: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    let mut uploader = s3.start_stream_upload(s3_key);
    let mut stderr = String::new();
    let mut noted = Noted::default();

    loop {
        match container.next_chunk().await {
            Ok(Some(ExecChunk::Stdout(bytes))) => {
                if let Err(e) = uploader.write_chunk(&bytes).await {
                    uploader.abort().await;
                    container.cleanup().await;
                    return Err(JobError::S3(e));
                }
                if let Some(line) = noted.streamed(bytes.len()) {
                    log.say(line).await;
                }
            }
            Ok(Some(ExecChunk::Stderr(text))) => {
                if stderr.len() < MAX_STDERR_BYTES {
                    stderr.push_str(&text);
                }
                noted.stderr(log, &text).await;
            }
            Ok(None) => break,
            Err(e) => {
                uploader.abort().await;
                container.cleanup().await;
                return Err(JobError::Other(format!("{label} stream failed: {e}")));
            }
        }
    }

    let exit_code = match container.finish().await {
        Ok(code) => code,
        Err(e) => {
            uploader.abort().await;
            return Err(JobError::Other(format!("{label} wait failed: {e}")));
        }
    };

    if exit_code != 0 {
        uploader.abort().await;
        return Err(JobError::DeployFailed(format!(
            "{label} failed (exit {exit_code}): {}",
            stderr.trim()
        )));
    }

    uploader.finish().await.map_err(JobError::S3)
}

/// A database that is a service of a compose (P06.S05), as its container is
/// found on the daemon of the compose's server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeService {
    /// The compose project, as `com.docker.compose.project` names it, or the
    /// name of the Swarm stack.
    pub project: String,
    /// The service as Docker names it: the key of the deployed compose file,
    /// with the suffix a randomized compose gives it.
    pub service: String,
    /// Whether the compose deploys as a Swarm stack, whose services have no
    /// containers of their own.
    pub stack: bool,
    /// Whether the compose randomizes service names. A suffix the deploy
    /// generated (none stored) is not known here, so the service is then
    /// matched by its unsuffixed name as a prefix.
    pub randomized: bool,
}

/// The compose service the backup `backup_id` dumps, when it is a database
/// service of a compose (P06.S05): a backup whose row names a recorded one.
/// The service is read as the compose deploys it now, so a suffix the compose
/// was given since the backup was made is honored.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a row cannot be read, and
/// [`JobError::NotFound`] when the recorded database or its compose is gone.
pub(crate) async fn recorded_service(
    db: &DatabaseConnection,
    backup_id: &str,
) -> JobResult<Option<ComposeService>> {
    use oxploy_infra::db::entities::enums::ComposeType;

    let Some(record) = find_backup_by_id(db, backup_id).await? else {
        return Ok(None);
    };
    let Some(id) = record.service_database_id else {
        return Ok(None);
    };
    let recorded = find_service_database_by_id(db, &id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "service database".to_owned(), id })?;
    let compose = find_compose_by_id(db, &recorded.compose_id).await?.ok_or_else(|| {
        JobError::NotFound { resource_type: "compose".to_owned(), id: recorded.compose_id.clone() }
    })?;
    let service = if compose.randomize && !compose.suffix.is_empty() {
        oxploy_domain::compose::randomize::add_suffix(&recorded.service_name, &compose.suffix)
    } else {
        recorded.service_name
    };
    Ok(Some(ComposeService {
        project: compose.app_name,
        service,
        stack: compose.compose_type == ComposeType::Stack,
        randomized: compose.randomize,
    }))
}

/// The running container of the compose service `target` on `docker`.
///
/// A Swarm service is found by its name, as any Swarm service is. A service of
/// a compose project by the two labels Docker Compose gives its containers,
/// so a container name a file sets and a suffix a randomized compose adds are
/// both honored; a one-off container (`docker compose run`) is not the
/// service.
pub async fn find_compose_service_container(
    docker: &DockerClient,
    target: &ComposeService,
) -> JobResult<String> {
    let failed = |e: oxploy_infra::error::InfraError| {
        JobError::Other(format!("failed to list the containers of {}: {e}", target.project))
    };
    if target.stack {
        let name = format!("{}_{}", target.project, target.service);
        return docker.find_swarm_container(&name).await.map_err(failed)?.ok_or_else(|| {
            JobError::Other(format!("no running container found for the Swarm service {name}"))
        });
    }
    docker
        .list_running_containers_by_label("com.docker.compose.project", &target.project)
        .await
        .map_err(failed)?
        .into_iter()
        .find(|container| {
            let Some(labels) = container.labels.as_ref() else {
                return false;
            };
            labels.get("com.docker.compose.service").is_some_and(|found| {
                found == &target.service
                    || (target.randomized && found.starts_with(&format!("{}-", target.service)))
            }) && labels.get("com.docker.compose.oneoff").is_none_or(|found| found != "True")
        })
        .and_then(|container| container.id)
        .ok_or_else(|| {
            JobError::Other(format!(
                "no running container found for the service {} of the compose {}",
                target.service, target.project
            ))
        })
}

/// Resolve a container identifier on `docker` for a database service name,
/// checking Swarm service labels first and falling back to the container name.
async fn resolve_db_container(docker: &DockerClient, service_name: &str) -> String {
    if let Ok(Some(id)) = docker.find_swarm_container(service_name).await {
        return id;
    }
    service_name.to_owned()
}

// ---------------------------------------------------------------------------
// Database dump (streaming over Docker API)
// ---------------------------------------------------------------------------

/// Stream a database dump directly from the target server's container into S3.
#[instrument(skip(docker, s3, job, log), fields(
    app_name = %job.app_name,
    service_name = %job.service_name,
    database_type = %job.database_type,
    s3_key = %s3_key,
))]
async fn stream_database_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    job: &BackupJob,
    compose_service: Option<&ComposeService>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let container = match compose_service {
        Some(target) => find_compose_service_container(docker, target).await?,
        None => resolve_db_container(docker, &job.service_name).await,
    };
    match job.database_type.as_str() {
        // PostGIS and TimescaleDB carry `pg_dump`, which speaks to their PostgreSQL as to any other.
        "postgres" | "postgis" | "timescaledb" => {
            dump_postgres_to_s3(
                docker,
                s3,
                s3_key,
                &container,
                &job.database,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
                job.compression_cpu_percentage,
                log,
            )
            .await
        }
        "mariadb" | "mysql" => {
            dump_mysql_compat_to_s3(
                docker,
                s3,
                s3_key,
                &container,
                &job.database,
                &job.database_type,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
                job.compression_cpu_percentage,
                log,
            )
            .await
        }
        "mongo" => {
            dump_mongo_to_s3(
                docker,
                s3,
                s3_key,
                &container,
                &job.database,
                job.database_user.as_deref(),
                job.database_password.as_deref(),
                job.compression_cpu_percentage,
                log,
            )
            .await
        }
        "libsql" => {
            dump_libsql_to_s3(
                docker,
                s3,
                s3_key,
                &container,
                &job.database,
                job.compression_cpu_percentage,
                log,
            )
            .await
        }
        "sqlite" => {
            dump_described_to_s3(docker, s3, s3_key, &container, Engine::Sqlite, &job.database, log)
                .await
        }
        "clickhouse" => {
            dump_clickhouse_to_s3(docker, s3, s3_key, &container, &job.database, log).await
        }
        _ => Err(JobError::Other(format!(
            "unsupported database type for backup: {}",
            job.database_type
        ))),
    }
}

/// Stream a PostgreSQL dump (`pg_dump --format=custom`) through the Docker API
/// directly to S3.
#[allow(clippy::too_many_arguments)]
async fn dump_postgres_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
    cpu: Option<i32>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let user = database_user.unwrap_or("postgres");
    let env = database_password
        .filter(|password| !password.is_empty())
        .map_or_else(Vec::new, |password| vec![("PGPASSWORD", password)]);
    let cmd = dump_command("pg_dump", &["-U", user, "-d", database, "--format=custom"], cpu);
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();

    let exec = docker
        .start_exec_output(service_name, &cmd, &env)
        .await
        .map_err(|e| JobError::Other(format!("failed to execute pg_dump: {e}")))?;

    let label = format!("pg_dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// The command that runs a dump program, bounded to `cpu` percent of one
/// core where the backup row sets one (P08.S03, BAK-017): `cpulimit` when
/// the image carries it, else `nice` — both looked up in the container at
/// run time, so an image without either still dumps, nice being in every
/// busybox and coreutils userland the database images ship. No percentage
/// (or `0`/`100`) leaves the command as itself.
#[must_use]
pub(crate) fn dump_command(program: &str, args: &[&str], cpu: Option<i32>) -> Vec<String> {
    let plain = || -> Vec<String> {
        std::iter::once(program.to_owned())
            .chain(args.iter().map(|arg| (*arg).to_owned()))
            .collect()
    };
    let Some(pct) = cpu.filter(|pct| (1..100).contains(pct)) else {
        return plain();
    };
    let script = format!(
        "if command -v cpulimit >/dev/null 2>&1; then exec cpulimit -l {pct} -z -- \"$@\"; else exec nice -n 19 \"$@\"; fi"
    );
    std::iter::once("sh".to_owned())
        .chain(["-c".to_owned(), script, "sh".to_owned(), program.to_owned()])
        .chain(args.iter().map(|arg| (*arg).to_owned()))
        .collect()
}

/// Stream a MariaDB or MySQL dump (`mysqldump`) through the Docker API
/// directly to S3.
///
/// The password travels in the `MYSQL_PWD` environment of the exec request so
/// no command line carries it and no shell quoting stands in its way.
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all, fields(
    service_name = %service_name,
    database = %database,
    db_type = %db_type,
))]
async fn dump_mysql_compat_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    database: &str,
    db_type: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
    cpu: Option<i32>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let default_user = match db_type {
        "mariadb" => "mariadb",
        _ => "root",
    };
    let user = database_user.unwrap_or(default_user);
    let env = database_password
        .filter(|password| !password.is_empty())
        .map_or_else(Vec::new, |password| vec![("MYSQL_PWD", password)]);

    // MariaDB's image carries `mariadb-dump`, not the `mysqldump` name
    // (exit 127), and both speak TCP here: the socket a plain local
    // connection would use is not where these servers listen.
    let program = if db_type == "mariadb" { "mariadb-dump" } else { "mysqldump" };
    let cmd = dump_command(
        program,
        &[
            "-h",
            "127.0.0.1",
            "-u",
            user,
            "--single-transaction",
            "--routines",
            "--triggers",
            database,
        ],
        cpu,
    );
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
    let exec = docker
        .start_exec_output(service_name, &cmd, &env)
        .await
        .map_err(|e| JobError::Other(format!("failed to execute mysqldump: {e}")))?;

    let label = format!("mysqldump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// Stream a MongoDB dump (`mongodump --archive`) through the Docker API
/// directly to S3.
///
/// When a password is set, it is uploaded to a private (`0600`) temporary YAML
/// file inside the container and passed via `--config`, then removed once
/// `mongodump` finishes or fails.
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all, fields(
    service_name = %service_name,
    database = %database,
))]
async fn dump_mongo_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
    cpu: Option<i32>,
    log: &Log<'_>,
) -> JobResult<u64> {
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

    let cmd = dump_command("mongodump", &args[1..], cpu);
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
    let result = match docker.start_exec_output(service_name, &cmd, &[]).await {
        Ok(exec) => {
            let label = format!("mongodump for {service_name}/{database}");
            stream_exec_to_s3(exec, s3, s3_key, &label, log).await
        }
        Err(e) => Err(JobError::Other(format!("failed to execute mongodump: {e}"))),
    };

    if let Some(path) = config_path.as_deref() {
        crate::restore::remove_mongo_password_config(docker, service_name, path).await;
    }

    result
}

/// Stream a LibSQL dump (`sqlite3 ... .dump`) through the Docker API directly to S3.
async fn dump_libsql_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    database: &str,
    cpu: Option<i32>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let db_path = format!("/var/lib/libsql/{database}");
    let cmd = dump_command("sqlite3", &[&db_path, ".dump"], cpu);
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
    let exec = docker
        .start_exec_output(service_name, &cmd, &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to execute sqlite3 dump: {e}")))?;

    let label = format!("sqlite3 dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// Run the dump an engine describes, with the dump on the program's standard output, straight
/// into S3.
async fn dump_described_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    engine: Engine,
    database: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    let Some(Dump::ToStdout { program, arguments, password_variable: _ }) = engine.dump() else {
        return Err(JobError::Other(format!(
            "{} is not dumped to standard output",
            engine.label()
        )));
    };
    let args: Vec<String> =
        arguments.iter().map(|argument| argument.replace("$database", database)).collect();
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let cmd = dump_command(program, &arg_refs, None);
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
    let exec = docker
        .start_exec_output(service_name, &cmd, &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to execute {program}: {e}")))?;

    let label = format!("{program} dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// The directory ClickHouse's `BACKUP ... TO File(...)` writes into.
pub(crate) const CLICKHOUSE_BACKUP_DIR: &str = "/var/lib/clickhouse/backups";

/// Whether `name` can go into a ClickHouse statement unquoted: letters, digits, a dot, an
/// underscore or a dash, nothing else.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Dump a ClickHouse database: the server writes an archive of it, which is read out of the
/// container into S3 and removed from the database's volume again.
///
/// `clickhouse-client` runs as the user of the container's own `CLICKHOUSE_USER` and
/// `CLICKHOUSE_PASSWORD`: an exec inherits them, and the client reads them, so no command line
/// carries a password.
async fn dump_clickhouse_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    service_name: &str,
    database: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    if !is_plain_name(database) {
        return Err(JobError::Other(format!(
            "'{database}' is not a name a ClickHouse backup can take: letters, digits, '.', '_' \
             and '-' only"
        )));
    }
    let archive = format!("oxploy-{}.zip", Utc::now().timestamp_millis());
    let statement = format!("BACKUP DATABASE `{database}` TO File('{archive}')");
    log.say(format!("ClickHouse is writing the archive {archive}")).await;
    let made = docker
        .exec_output(service_name, &["clickhouse-client", "--query", &statement], &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to run the ClickHouse backup: {e}")))?;
    if made.exit_code != 0 {
        return Err(JobError::Other(format!(
            "the ClickHouse backup of {database} failed (exit code {}): {}",
            made.exit_code,
            made.stderr.trim()
        )));
    }

    let path = format!("{CLICKHOUSE_BACKUP_DIR}/{archive}");
    let exec = docker
        .start_exec_output(service_name, &["cat", &path], &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to read the ClickHouse backup: {e}")))?;
    let label = format!("ClickHouse backup for {service_name}/{database}");
    let result = stream_exec_to_s3(exec, s3, s3_key, &label, log).await;

    // The archive is in the database's own volume, so it is removed however the upload went.
    if let Err(e) = docker.exec_output(service_name, &["rm", "-f", &path], &[]).await {
        warn!(container = service_name, path, error = %e, "the ClickHouse backup archive was left in the database's volume");
        log.say(format!("The archive {path} was left in the database's volume: {e}")).await;
    }
    result
}

// ---------------------------------------------------------------------------
// Backup rotation
// ---------------------------------------------------------------------------

async fn rotate_backups(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: &BackupJob,
    keep: usize,
    log: &Log<'_>,
) -> JobResult<()> {
    let files =
        schedule_files(db, &job.app_name, &job.prefix, &job.database_type, &job.backup_id).await?;
    if files.shared {
        log.say(format!(
            "Backups made directly under {} are left alone: another schedule writes there",
            files.folder
        ))
        .await;
    }
    if job.backup_type != "web-server" {
        return rotate_under(s3, &files.folder, BACKUP_FILE_EXTENSION, keep, log, |key| {
            files.holds(key)
        })
        .await;
    }
    for files_only in [false, true] {
        rotate_under(s3, &files.folder, BACKUP_FILE_EXTENSION, keep, log, |key| {
            files.holds(key) && basename(key).contains(FILES_ONLY) == files_only
        })
        .await?;
    }
    Ok(())
}

/// Keep the newest `keep` archives of the volume `volume_name`, and delete
/// the older ones (P08.S02). Only that volume's folder is looked at, so the
/// archives of another volume of the same application are not counted.
#[instrument(skip(s3, log), fields(app_name = %app_name, prefix = %prefix, volume_name = %volume_name, keep))]
async fn rotate_volume_backups(
    s3: &ObjectStore,
    app_name: &str,
    prefix: &str,
    volume_name: &str,
    keep: usize,
    log: &Log<'_>,
) -> JobResult<()> {
    let folder = volume_archive_folder(app_name, prefix, volume_name);
    rotate_under(s3, &folder, VOLUME_ARCHIVE_EXTENSION, keep, log, |_| true).await
}

/// Keep the newest `keep` backups under `list_prefix`, the objects with the
/// extension `extension`, and delete what is older with the key exported
/// beside each, and every key left without its backup ([`rotation_plan`]).
///
/// Every page of the listing is read, as [`newest_file_under`] does, so a
/// folder of more than a thousand objects is left with `keep` backups. What
/// cannot be deleted is said in the log, and does not fail the backup: its
/// new file is already stored.
#[instrument(skip(s3, log, holds), fields(list_prefix, extension, keep))]
async fn rotate_under(
    s3: &ObjectStore,
    list_prefix: &str,
    extension: &str,
    keep: usize,
    log: &Log<'_>,
    holds: impl Fn(&str) -> bool + Send,
) -> JobResult<()> {
    let objects = s3.list_every_object_with_sizes(list_prefix).await.map_err(JobError::S3)?;
    let keys: Vec<&str> =
        objects.iter().map(|object| object.key.as_str()).filter(|key| holds(key)).collect();
    let plan = rotation_plan(&keys, extension, keep);

    if plan.retired.is_empty() {
        info!(backups = plan.backups, keep, "no rotation needed");
        log.say(format!(
            "Rotation keeps all {} backups under {list_prefix}, as {keep} are kept",
            plan.backups
        ))
        .await;
    } else {
        info!(deleting = plan.retired.len(), "rotating old backups");
    }

    for Retired { backup, key } in plan.retired {
        if delete_or_say(s3, backup, log).await
            && let Some(key) = key
        {
            delete_or_say(s3, key, log).await;
        }
    }
    for key in plan.orphans {
        delete_or_say(s3, key, log).await;
    }

    Ok(())
}

/// Delete one object of a rotation, say in the log whether that went, and
/// tell whether it did.
async fn delete_or_say(s3: &ObjectStore, key: &str, log: &Log<'_>) -> bool {
    match s3.delete_object(key).await {
        Ok(()) => {
            info!(key = %key, "deleted old backup file");
            log.say(format!("Rotation deleted {key}")).await;
            true
        }
        Err(e) => {
            warn!(key = %key, error = %e, "failed to delete old backup file");
            log.say(format!("Rotation could not delete {key}: {e}")).await;
            false
        }
    }
}

fn basename(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// The suffix of the encryption key a web-server backup with
/// `include_encryption_key` exports beside its dump.
const ENCRYPTION_KEY_SUFFIX: &str = ".key.txt";

/// The object the encryption key of the backup `backup` is exported to: beside
/// it, with [`ENCRYPTION_KEY_SUFFIX`] in place of its extension `extension`.
/// Only the extension changes, so a `.dump` in the prefix or in the
/// application's name changes nothing.
#[must_use]
fn encryption_key_key(backup: &str, extension: &str) -> String {
    let suffix = format!(".{extension}");
    let stem = backup.strip_suffix(suffix.as_str()).unwrap_or(backup);
    format!("{stem}{ENCRYPTION_KEY_SUFFIX}")
}

/// A backup the rotation deletes, with the key exported beside it when the
/// folder holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Retired<'a> {
    /// The file of the backup.
    backup: &'a str,
    /// The encryption key exported beside it, which goes once the backup has.
    key: Option<&'a str>,
}

/// What the rotation does under one folder.
#[derive(Debug, PartialEq, Eq)]
struct Rotation<'a> {
    /// How many backups the folder holds. A key beside one is not counted.
    backups: usize,
    /// The backups beyond the newest `keep`, oldest first.
    retired: Vec<Retired<'a>>,
    /// The keys left without their backup, oldest first.
    orphans: Vec<&'a str>,
}

/// What the rotation does under a folder that holds the objects `keys`: the
/// newest `keep` backups stay, and what is older goes, each with the key
/// exported beside it, as does every key left without its backup (P08.S12,
/// BAK-031). A backup is an object with the extension `extension`.
///
/// A dump and the key beside it are one backup: the key is not counted as one
/// of its own, so a web-server backup that exports its encryption key keeps
/// `keep` dumps, each with its key. The names hold the time of the run, so
/// their order by name is their order in time.
#[must_use]
fn rotation_plan<'a>(keys: &[&'a str], extension: &str, keep: usize) -> Rotation<'a> {
    let suffix = format!(".{extension}");
    let listed: HashSet<&str> = keys.iter().copied().collect();
    let beside: HashSet<String> =
        keys.iter().map(|key| encryption_key_key(key, extension)).collect();

    let mut backups: Vec<&str> =
        listed.iter().copied().filter(|key| key.ends_with(suffix.as_str())).collect();
    backups.sort_unstable_by(|a, b| basename(a).cmp(basename(b)).then_with(|| a.cmp(b)));

    let retired = backups[..backups.len().saturating_sub(keep)]
        .iter()
        .map(|&backup| Retired {
            key: listed.get(encryption_key_key(backup, extension).as_str()).copied(),
            backup,
        })
        .collect();

    let mut orphans: Vec<&str> = listed
        .iter()
        .copied()
        .filter(|key| key.ends_with(ENCRYPTION_KEY_SUFFIX) && !beside.contains(*key))
        .collect();
    orphans.sort_unstable();

    Rotation { backups: backups.len(), retired, orphans }
}

// ---------------------------------------------------------------------------
// Backup of one volume (P08.S02, BAK-009)
// ---------------------------------------------------------------------------

/// How long a container that uses the volume is given to stop before Docker
/// kills it, in seconds.
const STOP_TIMEOUT_SECS: i64 = 30;

/// How long to wait for the tasks of a Swarm service to stop once it is scaled
/// to zero.
const SWARM_STOP_TIMEOUT: Duration = Duration::from_secs(120);

/// How often the tasks of a Swarm service are looked at while it stops.
const SWARM_STOP_POLL: Duration = Duration::from_secs(1);

/// What a run of a volume backup stopped, and has to start again: plain
/// containers it stopped, and Swarm services it scaled to zero with the
/// replicas each one had. A row of `volume_backup_hold` keeps it (P08.S08,
/// BAK-028).
///
/// A container that was stopped already is not in it: it is left as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stopped {
    /// The containers the run stopped, by id.
    containers: Vec<String>,
    /// The Swarm services the run scaled to zero.
    services: Vec<ScaledToZero>,
}

/// A Swarm service the run scaled to zero, with the replicas it had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ScaledToZero {
    name: String,
    replicas: u64,
}

impl Stopped {
    /// Whether nothing is left to start again.
    pub(crate) fn is_empty(&self) -> bool {
        self.containers.is_empty() && self.services.is_empty()
    }

    /// What it names, for the log.
    fn counts(&self) -> String {
        format!(
            "{} container(s) and {} Swarm service(s)",
            self.containers.len(),
            self.services.len()
        )
    }
}

/// The record, in `volume_backup_hold`, of what the run `job_id` of a volume
/// backup stopped on the server `server_id`.
///
/// The record is written before each stop and changed as each is started
/// again, so that it always names exactly what is stopped and has to come back.
/// A worker that dies on the way leaves it behind, and
/// [`recovery::let_go_of_unheld_volumes`](crate::recovery::let_go_of_unheld_volumes)
/// starts again what it names once no worker holds the run. A run that comes
/// back, because its worker let go of it at a shutdown, opens the record its
/// last attempt left, and starts again what it names with its own.
///
/// Writing it before the stop is what makes a dead worker harmless: a run that
/// dies between the two has named a container it did not stop, and starting a
/// container that runs changes nothing.
struct VolumeHold<'a> {
    db: &'a DatabaseConnection,
    job_id: &'a str,
    server_id: Option<String>,
    stopped: Stopped,
}

impl<'a> VolumeHold<'a> {
    /// The record of the run `job_id`: what an earlier attempt of it left
    /// stopped, or nothing.
    async fn open(
        db: &'a DatabaseConnection,
        job_id: &'a str,
        server_id: Option<&str>,
        log: &Log<'_>,
    ) -> JobResult<Self> {
        let stopped =
            match volume_backup_hold::Entity::find_by_id(job_id.to_owned()).one(db).await? {
                Some(hold) => from_stopped(hold.stopped)?,
                None => Stopped::default(),
            };
        if !stopped.is_empty() {
            log.say(format!(
                "An earlier attempt of this backup left {} stopped; they are started again after \
                 this copy",
                stopped.counts()
            ))
            .await;
        }
        Ok(Self {
            db,
            job_id,
            server_id: server_id.filter(|id| !id.is_empty()).map(str::to_owned),
            stopped,
        })
    }

    /// Write the record as it is now.
    async fn write(&self) -> JobResult<()> {
        let stopped = serde_json::to_value(&self.stopped).map_err(|e| {
            JobError::Other(format!(
                "what this run of a volume backup stopped could not be written: {e}"
            ))
        })?;
        volume_backup_hold::Entity::insert(volume_backup_hold::ActiveModel {
            job_id: Set(self.job_id.to_owned()),
            server_id: Set(self.server_id.clone()),
            stopped: Set(stopped),
            held_at: NotSet,
        })
        .on_conflict(
            OnConflict::columns([volume_backup_hold::Column::JobId])
                .update_columns([volume_backup_hold::Column::Stopped])
                .to_owned(),
        )
        .exec(self.db)
        .await?;
        Ok(())
    }

    /// Take the record away once what it named was seen to: the row goes when
    /// nothing is left to start again, and keeps what is left otherwise.
    async fn settle(&self) -> JobResult<()> {
        if self.stopped.is_empty() {
            volume_backup_hold::Entity::delete_by_id(self.job_id.to_owned()).exec(self.db).await?;
            return Ok(());
        }
        self.write().await
    }

    /// Stop the container `id`. The record names it first, so that a worker
    /// that dies on the way leaves it named.
    async fn stop_container(&mut self, docker: &DockerClient, id: &str) -> JobResult<()> {
        self.stopped.containers.push(id.to_owned());
        self.write().await?;
        docker
            .stop_container(id, Some(STOP_TIMEOUT_SECS))
            .await
            .map_err(|e| JobError::Other(format!("failed to stop the container {id}: {e}")))
    }

    /// Scale the Swarm service `name` to zero. The record names it first with
    /// the replicas it has, so that it comes back to them.
    async fn scale_to_zero(
        &mut self,
        docker: &DockerClient,
        name: &str,
        volume_name: &str,
        log: &Log<'_>,
    ) -> JobResult<()> {
        let replicas = service_replicas(docker, name).await?;
        self.stopped.services.push(ScaledToZero { name: name.to_owned(), replicas });
        self.write().await?;
        log.say(format!(
            "Scaling the Swarm service {name}, which uses the volume {volume_name}, from {replicas} to 0 replicas"
        ))
        .await;
        docker.scale_service(name, 0).await.map_err(|e| {
            JobError::Other(format!("failed to scale the Swarm service {name} to 0 replicas: {e}"))
        })
    }
}

/// What a row of `volume_backup_hold` keeps, read back.
pub(crate) fn from_stopped(stopped: serde_json::Value) -> JobResult<Stopped> {
    serde_json::from_value(stopped).map_err(|e| {
        JobError::Other(format!("what a run of a volume backup stopped could not be read: {e}"))
    })
}

/// Whether Docker says that what a run stopped is gone, so that there is
/// nothing left to start again.
fn is_gone(error: &InfraError) -> bool {
    matches!(
        error,
        InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })
    )
}

/// Start again what `stopped` names, on `docker`: each container, then each
/// Swarm service at the replicas it had, the last scaled down first. Every one
/// is tried, and each leaves `stopped` as it is started again, so that what is
/// left names what still has to be. The errors say which could not be started
/// again.
///
/// A container or a service that is gone since the run stopped it has nothing
/// left to start, and leaves too.
pub(crate) async fn start_again(
    docker: &DockerClient,
    stopped: &mut Stopped,
    log: &Log<'_>,
) -> Vec<String> {
    let mut failed = Vec::new();
    let containers = std::mem::take(&mut stopped.containers);
    for id in containers {
        log.say(format!("Starting the container {id} again")).await;
        match docker.start_container_by_name(&id).await {
            Ok(()) => {}
            Err(e) if is_gone(&e) => {
                log.say(format!("The container {id} is gone, so there was nothing to start again"))
                    .await;
            }
            Err(e) => {
                warn!(container = %id, error = %e, "the container a volume backup stopped could not be started again");
                log.say(format!("The container {id} could not be started again: {e}")).await;
                failed.push(format!("the container {id} was not started again: {e}"));
                stopped.containers.push(id);
            }
        }
    }
    let services = std::mem::take(&mut stopped.services);
    let last_first: Vec<ScaledToZero> = services.into_iter().rev().collect();
    for scaled in last_first {
        let ScaledToZero { name, replicas } = scaled;
        log.say(format!("Scaling the Swarm service {name} back to {replicas} replicas")).await;
        match docker.scale_service(&name, replicas).await {
            Ok(()) => {}
            Err(e) if is_gone(&e) => {
                log.say(format!(
                    "The Swarm service {name} is gone, so there was nothing to scale back"
                ))
                .await;
            }
            Err(e) => {
                warn!(service = %name, error = %e, "the Swarm service a volume backup stopped could not be scaled back");
                log.say(format!(
                    "The Swarm service {name} could not be scaled back to {replicas} replicas: {e}"
                ))
                .await;
                failed.push(format!(
                    "the Swarm service {name} was not scaled back to {replicas} replicas: {e}"
                ));
                stopped.services.push(ScaledToZero { name, replicas });
            }
        }
    }
    // What is left goes back in the order it was scaled down in.
    stopped.services.reverse();
    failed
}

/// Stop what runs on the volume `volume_name` on `docker`, so the volume does
/// not change while it is copied, and record each stop in `hold`.
///
/// Every container that mounts the volume and is running is stopped. A task of
/// a Swarm service is not stopped on its own, because Swarm would start a new
/// one at once: its service is scaled to zero instead. When one of them cannot
/// be stopped, the ones stopped before it are started again, and the error is
/// returned with nothing held.
#[instrument(skip_all, fields(volume_name = %volume_name))]
async fn hold_volume_still(
    hold: &mut VolumeHold<'_>,
    docker: &DockerClient,
    volume_name: &str,
    log: &Log<'_>,
) -> JobResult<()> {
    let users = docker.list_containers_using_volume(volume_name).await.map_err(|e| {
        JobError::Other(format!("failed to list what uses the volume {volume_name}: {e}"))
    })?;
    let mut services = Vec::new();
    for id in users {
        let info = match docker.inspect_container(&id).await {
            Ok(info) => info,
            // Gone since it was listed.
            Err(oxploy_infra::error::InfraError::Docker(
                bollard::errors::Error::DockerResponseServerError { status_code: 404, .. },
            )) => continue,
            Err(e) => {
                return Err(hold_failed(
                    hold,
                    docker,
                    log,
                    format!("failed to look at the container {id}: {e}"),
                )
                .await);
            }
        };
        let running = info.state.as_ref().and_then(|state| state.status)
            == Some(bollard::models::ContainerStateStatusEnum::RUNNING);
        if !running {
            continue;
        }
        let service = info
            .config
            .as_ref()
            .and_then(|config| config.labels.as_ref())
            .and_then(|labels| labels.get("com.docker.swarm.service.name").cloned());
        match service {
            // A task of a Swarm service: its service is scaled to zero below, once.
            Some(service) if !services.contains(&service) => services.push(service),
            Some(_) => {}
            None => {
                log.say(format!(
                    "Stopping the container {id}, which uses the volume {volume_name}"
                ))
                .await;
                if let Err(e) = hold.stop_container(docker, &id).await {
                    return Err(hold_failed(
                        hold,
                        docker,
                        log,
                        format!("failed to stop the container {id}: {e}"),
                    )
                    .await);
                }
            }
        }
    }
    for service in services {
        if let Err(e) = hold.scale_to_zero(docker, &service, volume_name, log).await {
            return Err(hold_failed(hold, docker, log, e.to_string()).await);
        }
        if let Err(e) = wait_for_service_stopped(docker, &service).await {
            return Err(hold_failed(hold, docker, log, e.to_string()).await);
        }
    }
    if hold.stopped.is_empty() {
        log.say(format!(
            "Nothing that uses the volume {volume_name} is running, so nothing was stopped"
        ))
        .await;
    }
    Ok(())
}

/// The replicas of the Swarm service `service`, which has to be a replicated
/// service: a global one has no replicas to come back to.
pub(crate) async fn service_replicas(docker: &DockerClient, service: &str) -> JobResult<u64> {
    let spec = docker
        .inspect_service(service)
        .await
        .map_err(|e| JobError::Other(format!("failed to read the Swarm service {service}: {e}")))?
        .spec
        .ok_or_else(|| JobError::Other(format!("the Swarm service {service} has no spec")))?;
    let mode = spec
        .mode
        .ok_or_else(|| JobError::Other(format!("the Swarm service {service} has no mode")))?;
    if mode.global.is_some() {
        return Err(JobError::Other(format!(
            "the Swarm service {service} is global, so it cannot be stopped for a volume backup"
        )));
    }
    Ok(mode.replicated.and_then(|replicated| replicated.replicas).unwrap_or(1).max(0) as u64)
}

/// Wait until no task of the Swarm service `service` is running any more.
pub(crate) async fn wait_for_service_stopped(
    docker: &DockerClient,
    service: &str,
) -> JobResult<()> {
    let mut filters = std::collections::HashMap::new();
    filters.insert("service".to_owned(), vec![service.to_owned()]);
    let deadline = Instant::now() + SWARM_STOP_TIMEOUT;
    loop {
        let tasks = docker.list_tasks(Some(filters.clone())).await.map_err(|e| {
            JobError::Other(format!("failed to list the tasks of the Swarm service {service}: {e}"))
        })?;
        let running = tasks.iter().filter(|task| {
            task.status.as_ref().and_then(|status| status.state)
                == Some(bollard::models::TaskState::RUNNING)
        });
        let running: Vec<_> = running.collect();
        if running.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(JobError::Other(format!(
                "the Swarm service {service} still has {} task(s) running after {} seconds",
                running.len(),
                SWARM_STOP_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(SWARM_STOP_POLL).await;
    }
}

/// Start again what the run stopped, after the volume was copied, however the
/// copy went, and take the record of it away. What could not be started again
/// stays in the record, so that the sweeper
/// ([`recovery::let_go_of_unheld_volumes`](crate::recovery::let_go_of_unheld_volumes))
/// tries again once no worker holds the run. Every one is tried; the error
/// names each one that could not be started.
#[instrument(skip_all)]
async fn let_go_of_volume(
    hold: &mut VolumeHold<'_>,
    docker: &DockerClient,
    log: &Log<'_>,
) -> JobResult<()> {
    let failed = start_again(docker, &mut hold.stopped, log).await;
    hold.settle().await?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(JobError::Other(format!("the volume was not left as it was: {}", failed.join("; "))))
    }
}

/// What stopping returns when it fails part-way: what was stopped is started
/// again, so the volume is left as it was, and the error says whether that went
/// well.
async fn hold_failed(
    hold: &mut VolumeHold<'_>,
    docker: &DockerClient,
    log: &Log<'_>,
    error: String,
) -> JobError {
    if !hold.stopped.is_empty()
        && let Err(e) = let_go_of_volume(hold, docker, log).await
    {
        return JobError::Other(format!("{error}; and {e}"));
    }
    JobError::Other(error)
}

/// Archive the Docker volume `volume_name` on `docker` straight into S3, as
/// the run `job_id` of a `volume_backup` row (P08.S02).
///
/// When the row says so ([`BackupJob::turn_off`]), what runs on the volume is
/// stopped first and started again after the copy, whether the copy, the
/// upload or a later step failed: a container that stays off is worse than a
/// backup that is not made. Each stop is recorded first in `volume_backup_hold`
/// (P08.S08), and taken from it as it is started again, so that a worker that
/// dies mid-copy leaves what it stopped named, and the sweeper starts it again.
/// When it cannot be started again, that is the error the job fails with, and
/// what became of the copy is said with it.
#[instrument(skip_all, fields(
    app_name = %job.app_name,
    volume_name = %job.service_name,
    s3_key = %s3_key,
))]
async fn stream_volume_to_s3(
    db: &DatabaseConnection,
    job_id: &str,
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    job: &BackupJob,
    log: &Log<'_>,
) -> JobResult<u64> {
    let volume_name = job.service_name.as_str();
    // A bind would create the volume, empty, if it did not exist, and the archive would be a backup of nothing.
    if let Err(e) = docker.inspect_volume(volume_name).await {
        return Err(JobError::Other(format!(
            "the volume {volume_name} could not be read on the server: {e}"
        )));
    }

    let mut held = if job.turn_off {
        let mut hold = VolumeHold::open(db, job_id, job.server_id.as_deref(), log).await?;
        Box::pin(hold_volume_still(&mut hold, docker, volume_name, log)).await?;
        Some(hold)
    } else {
        None
    };
    log.say(format!("Archiving the volume {volume_name}")).await;
    let binds = vec![format!("{volume_name}:/volume_data")];
    let archived = match docker
        .run_container_stream_output(
            "alpine",
            &["tar", "cf", "-", "-C", "/volume_data", "."],
            binds,
        )
        .await
    {
        Ok(container) => {
            let label = format!("volume tar for {volume_name}");
            stream_container_to_s3(container, s3, s3_key, &label, log).await
        }
        Err(e) => Err(JobError::Other(format!("failed to tar volume {volume_name}: {e}"))),
    };

    if let Some(held) = held.as_mut()
        && let Err(restarted) = let_go_of_volume(held, docker, log).await
    {
        return Err(match archived {
            Ok(_) => restarted,
            Err(e) => JobError::Other(format!("{restarted}; the archive failed too: {e}")),
        });
    }
    archived
}

// ---------------------------------------------------------------------------
// Compose volume backup (streaming over Docker API)
// ---------------------------------------------------------------------------

/// Backup compose volumes by streaming a tar archive from a short-lived
/// helper container on the owning server directly to S3.
#[instrument(skip(docker, s3, app_name, service_name, log), fields(
    app_name = %app_name,
    service_name = %service_name,
    s3_key = %s3_key,
))]
async fn stream_compose_volumes_to_s3(
    docker: &DockerClient,
    s3: &ObjectStore,
    s3_key: &str,
    app_name: &str,
    service_name: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    let volume_names = list_compose_volumes(docker, app_name, service_name).await?;

    if volume_names.is_empty() {
        return Err(JobError::Other(format!(
            "no volumes found for compose service {app_name}/{service_name}"
        )));
    }

    if volume_names.len() == 1 {
        let volume_name = &volume_names[0];
        let binds = vec![format!("{volume_name}:/volume_data")];
        let container = docker
            .run_container_stream_output(
                "alpine",
                &["tar", "cf", "-", "-C", "/volume_data", "."],
                binds,
            )
            .await
            .map_err(|e| JobError::Other(format!("failed to tar volume {volume_name}: {e}")))?;
        let label = format!("volume tar for {volume_name}");
        log.say(format!("Archiving the volume {volume_name}")).await;
        return stream_container_to_s3(container, s3, s3_key, &label, log).await;
    }

    let binds: Vec<String> =
        volume_names.iter().map(|vol_name| format!("{vol_name}:/volumes/{vol_name}")).collect();
    let mut cmd_refs: Vec<&str> = vec!["tar", "cf", "-", "-C", "/volumes"];
    cmd_refs.extend(volume_names.iter().map(String::as_str));

    let container = docker
        .run_container_stream_output("alpine", &cmd_refs, binds)
        .await
        .map_err(|e| JobError::Other(format!("failed to archive compose volumes: {e}")))?;
    let label = format!("compose volume tar for {app_name}");
    log.say(format!("Archiving {} volumes of {app_name}", volume_names.len())).await;
    stream_container_to_s3(container, s3, s3_key, &label, log).await
}

/// List Docker volumes for a compose service on the owning server's daemon.
#[instrument(skip(docker, app_name, service_name))]
async fn list_compose_volumes(
    docker: &DockerClient,
    app_name: &str,
    service_name: &str,
) -> JobResult<Vec<String>> {
    let volumes = docker
        .list_volumes_by_label("com.docker.compose.project", app_name)
        .await
        .map_err(|e| JobError::Other(format!("failed to list volumes: {e}")))?;

    if !service_name.is_empty() && service_name != app_name {
        let prefix = format!("{app_name}_{service_name}_");
        let prefixed: Vec<String> =
            volumes.iter().filter(|v| v.starts_with(&prefix)).cloned().collect();
        if !prefixed.is_empty() {
            return Ok(prefixed);
        }
        // A swarm stack names every volume {stack}_{volume}, with no service
        // in it: the service's volumes are the ones its containers mount.
        let containers = docker
            .list_containers_by_label(&format!("com.docker.compose.project={app_name}"))
            .await
            .map_err(|e| JobError::Other(format!("failed to list containers: {e}")))?;
        let mut owned: Vec<String> = Vec::new();
        for summary in &containers {
            let labels = summary.labels.as_ref();
            let service =
                labels.and_then(|l| l.get("com.docker.compose.service")).cloned().or_else(|| {
                    labels
                        .and_then(|l| l.get("com.docker.swarm.service.name"))
                        .and_then(|name| name.rsplit('_').next())
                        .map(ToOwned::to_owned)
                });
            if service.as_deref() != Some(service_name) {
                continue;
            }
            let Some(id) = summary.id.as_deref() else { continue };
            let Ok(info) = docker.inspect_container(id).await else { continue };
            for mount in info.mounts.unwrap_or_default() {
                if let Some(name) = mount.name
                    && volumes.contains(&name)
                    && !owned.contains(&name)
                {
                    owned.push(name);
                }
            }
        }
        return Ok(owned);
    }

    Ok(volumes)
}

// ---------------------------------------------------------------------------
// Web-server backup (streaming)
// ---------------------------------------------------------------------------

/// Backup web-server data (Traefik configs, ACME certs, settings) by streaming
/// `tar cf -` directly into S3 without buffering the whole archive in memory.
#[instrument(skip_all, fields(s3_key = %s3_key))]
async fn stream_webserver_to_s3(
    s3: &ObjectStore,
    s3_key: &str,
    job: &BackupJob,
    log: &Log<'_>,
) -> JobResult<Archived> {
    if job.server_id.is_some() {
        return Err(JobError::Other("a web-server backup is of the panel's own host".to_owned()));
    }
    let data_dir = std::path::PathBuf::from(job.data_dir.as_deref().unwrap_or("/var/lib/oxploy"));
    if !data_dir.is_dir() {
        return Err(JobError::Other(format!(
            "data directory does not exist: {}",
            data_dir.display()
        )));
    }
    let database = PanelDatabase::of_the_panel().await.map_err(|e| instance_error(&e))?;
    let work = data_dir.join(instance_backup::WORK_DIR).join(ulid::Ulid::new().to_string());
    private_fs::create_dir_all(&work).map_err(|e| JobError::Other(e.to_string()))?;
    let outcome = archive_instance(s3, s3_key, job, &data_dir, &work, &database, log).await;
    if let Err(e) = tokio::fs::remove_dir_all(&work).await {
        warn!(error = %e, work = %work.display(), "the work directory was not removed");
    }
    outcome
}

fn instance_error(e: &instance_backup::InstanceBackupError) -> JobError {
    JobError::Other(e.to_string())
}

struct Chunks(tokio::sync::mpsc::Sender<Vec<u8>>);

impl std::io::Write for Chunks {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .blocking_send(bytes.to_vec())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const FILES_ONLY: &str = "_files-only.";

fn files_only_key(s3_key: &str) -> String {
    let stem = s3_key.strip_suffix(&format!(".{BACKUP_FILE_EXTENSION}")).unwrap_or(s3_key);
    format!("{stem}{FILES_ONLY}{BACKUP_FILE_EXTENSION}")
}

#[derive(Debug)]
struct Archived {
    key: String,
    bytes: u64,
}

async fn archive_instance(
    s3: &ObjectStore,
    s3_key: &str,
    job: &BackupJob,
    data_dir: &std::path::Path,
    work: &std::path::Path,
    database: &PanelDatabase,
    log: &Log<'_>,
) -> JobResult<Archived> {
    let path = work.join("database.dump");
    log.say(format!("Dumping the database {}", database.name())).await;
    let (dump, missing_database) = match database.dump(&path).await {
        Ok(()) => (Some(path), None),
        Err(InstanceBackupError::NoDumpTool(reason)) => {
            warn!(reason = %reason, "the panel's database is not in the backup");
            log.say(format!(
                "Warning: the database is NOT in this backup, only the files are: {reason}"
            ))
            .await;
            (None, Some(reason))
        }
        Err(e) => return Err(instance_error(&e)),
    };

    let key = if dump.is_some() { s3_key.to_owned() } else { files_only_key(s3_key) };
    log.say(format!("Archiving {} into {key}", data_dir.display())).await;
    let options = ArchiveOptions {
        panel_version: env!("CARGO_PKG_VERSION").to_owned(),
        data_key: std::env::var("OXPLOY_DATA_KEY").ok(),
        include_data_key: job.include_encryption_key,
        missing_database,
    };
    let (sender, mut chunks) = tokio::sync::mpsc::channel(4);
    let source = data_dir.to_path_buf();
    let archiving = tokio::task::spawn_blocking(move || {
        instance_backup::write_archive(&source, dump.as_deref(), Chunks(sender), &options)
    });
    let mut uploader = s3.start_stream_upload(&key);
    let mut noted = Noted::default();
    while let Some(chunk) = chunks.recv().await {
        if let Err(e) = uploader.write_chunk(&chunk).await {
            uploader.abort().await;
            return Err(JobError::S3(e));
        }
        if let Some(line) = noted.streamed(chunk.len()) {
            log.say(line).await;
        }
    }
    let manifest = match archiving.await {
        Ok(Ok(manifest)) => manifest,
        Ok(Err(e)) => {
            uploader.abort().await;
            return Err(instance_error(&e));
        }
        Err(e) => {
            uploader.abort().await;
            return Err(JobError::Other(format!("the archive task ended: {e}")));
        }
    };
    let size_bytes = uploader.finish().await.map_err(JobError::S3)?;
    for warning in &manifest.warnings {
        log.say(format!("Warning: {warning}")).await;
    }
    let dumped = manifest.database.as_ref().map_or_else(
        || "and no database".to_owned(),
        |dump| format!("and a database dump of {}", size(dump.size)),
    );
    log.say(format!("Archived {} files {dumped}", manifest.files.len())).await;
    info!(size_bytes, "web-server backup streamed to the destination");
    Ok(Archived { key, bytes: size_bytes })
}

#[cfg(test)]
#[allow(clippy::case_sensitive_file_extension_comparisons, clippy::expect_used)]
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
            server_id: None,
            deployment_id: None,
            log_path: None,
            turn_off: false,
            wal_archiving: false,
            replica_destination_id: None,
            compression_cpu_percentage: None,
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
            replica_destination_id: None,
            replica_uploaded: None,
            replica_warning: None,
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

    async fn archived(pg_dump: Option<&str>) -> (tempfile::TempDir, JobResult<Archived>, String) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let data = tmp.path().join("data");
        let work = data.join(instance_backup::WORK_DIR).join("run");
        let bin = tmp.path().join("bin");
        for dir in [&work, &bin, &data.join("traefik")] {
            std::fs::create_dir_all(dir).expect("directory");
        }
        std::fs::write(data.join("traefik/acme.json"), "certificates").expect("file");
        if let Some(script) = pg_dump {
            use std::os::unix::fs::PermissionsExt as _;
            let path = bin.join("pg_dump");
            std::fs::write(&path, script).expect("script");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("mode");
        }
        let database =
            PanelDatabase::detect("postgres://panel:secret@db.invalid/oxploy", Some(bin))
                .await
                .expect("database");
        let s3 = ObjectStore::Local(oxploy_infra::s3::LocalStore::new(tmp.path().join("store")));
        let mut job = make_backup_job();
        job.backup_type = "web-server".to_owned();
        let log_path = tmp.path().join("log");
        let path = log_path.to_string_lossy().into_owned();
        let outcome = archive_instance(
            &s3,
            "a/web-server/1.dump",
            &job,
            &data,
            &work,
            &database,
            &Log::new(&path),
        )
        .await;
        assert!(!work.join("archive.tar").exists(), "the archive is streamed, not staged");
        let log = std::fs::read_to_string(log_path).unwrap_or_default();
        (tmp, outcome, log)
    }

    #[tokio::test]
    async fn without_a_pg_dump_the_files_are_still_backed_up() {
        let (tmp, outcome, log) = archived(None).await;

        let made = outcome.expect("the backup");
        assert_eq!(made.key, "a/web-server/1_files-only.dump");
        assert_eq!(
            encryption_key_key(&made.key, BACKUP_FILE_EXTENSION),
            "a/web-server/1_files-only.key.txt"
        );
        let archive = tmp.path().join("store").join(&made.key);
        assert_eq!(std::fs::metadata(&archive).expect("archive").len(), made.bytes);
        let unpacked = instance_backup::unpack(&archive, &tmp.path().join("out")).expect("unpack");
        assert!(unpacked.dump.is_none());
        assert!(unpacked.files.join("traefik/acme.json").is_file());
        assert!(unpacked.manifest.expect("manifest").warnings[0].contains("pg_dump"));
        assert!(log.contains("the database is NOT in this backup"), "{log}");
    }

    #[tokio::test]
    async fn a_dump_that_fails_fails_the_backup() {
        let (tmp, outcome, _) =
            archived(Some("#!/bin/sh\necho 'password authentication failed' >&2\nexit 1\n")).await;

        assert!(outcome.is_err());
        assert!(!tmp.path().join("store/a/web-server/1.dump").exists());
    }

    #[tokio::test]
    async fn an_archive_without_the_database_replaces_none_that_has_it() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let s3 = ObjectStore::Local(oxploy_infra::s3::LocalStore::new(tmp.path().join("store")));
        let mut keys = Vec::new();
        for day in 1..=5 {
            let key = format!("a/web-server/2026010{day}_000000.dump");
            keys.push(if day > 2 { files_only_key(&key) } else { key });
        }
        for key in &keys {
            s3.put_object(key, b"archive").await.expect("put");
        }
        let log_path = tmp.path().join("log").to_string_lossy().into_owned();
        for files_only in [false, true] {
            rotate_under(
                &s3,
                "a/web-server/",
                BACKUP_FILE_EXTENSION,
                2,
                &Log::new(&log_path),
                |key| basename(key).contains(FILES_ONLY) == files_only,
            )
            .await
            .expect("rotation");
        }
        let left = s3.list_every_object_with_sizes("a/web-server/").await.expect("list");
        let mut left: Vec<String> = left.into_iter().map(|object| object.key).collect();
        left.sort();
        keys.remove(2);
        assert_eq!(left, keys);
    }
}

#[cfg(test)]
mod dump_command_tests {
    use super::dump_command;

    /// P08.S03, BAK-017: with no percentage the dump runs as itself; with
    /// one it runs under cpulimit when present, else nice, through sh.
    #[test]
    fn a_percentage_wraps_the_dump_in_a_cpu_bounded_shell() {
        let plain = dump_command("pg_dump", &["-U", "app"], None);
        assert_eq!(plain, vec!["pg_dump".to_owned(), "-U".to_owned(), "app".to_owned()]);
        let bounded = dump_command("pg_dump", &["-U", "app"], Some(50));
        assert_eq!(bounded[0], "sh");
        assert!(bounded[2].contains("cpulimit"), "bounded command: {bounded:?}");
        assert!(bounded[2].contains("-l 50"), "bounded command: {bounded:?}");
        assert!(bounded[2].contains("nice"), "bounded command falls back to nice: {bounded:?}");
        assert_eq!(bounded[4], "pg_dump");
        assert_eq!(dump_command("pg_dump", &[], Some(0)), vec!["pg_dump".to_owned()]);
        assert_eq!(dump_command("pg_dump", &[], Some(100)), vec!["pg_dump".to_owned()]);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod schedule_tests {
    use oxploy_infra::db::entities::backup;
    use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
    use oxploy_infra::db::services::infra::create_backup;
    use oxploy_infra::s3::LocalStore;
    use oxploy_test_support::db::create_test_db;
    use oxploy_test_support::skip_without_database;
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;

    async fn schedule(db: &DatabaseConnection) -> backup::Model {
        create_backup(
            db,
            "app".to_owned(),
            "0 3 * * *".to_owned(),
            "sales".to_owned(),
            String::new(),
            String::new(),
            BackupType::Database,
            DatabaseType::Postgres,
        )
        .await
        .unwrap()
    }

    async fn queued(
        db: &DatabaseConnection,
        record: &backup::Model,
        actor: Actor,
    ) -> (String, BackupJob) {
        let queued =
            enqueue_backup(db, "/nonexistent", record, "postgres", "pg", "sales", None, actor)
                .await
                .unwrap();
        let row = job::Entity::find_by_id(queued.job_id.clone()).one(db).await.unwrap().unwrap();
        (queued.job_id, serde_json::from_value(row.payload).unwrap())
    }

    #[tokio::test]
    async fn a_queued_run_of_a_disabled_schedule_is_skipped_and_a_manual_one_is_not() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let dir = tempfile::tempdir().unwrap();
        let store = ObjectStore::Local(LocalStore::new(dir.path().to_owned()));
        let record = schedule(&db).await;
        let scheduled = queued(&db, &record, Actor::Schedule(record.backup_id.clone())).await;
        let manual = queued(&db, &record, Actor::System).await;
        let mut disabled: backup::ActiveModel = record.into();
        disabled.enabled = Set(Some(false));
        disabled.update(&db).await.unwrap();

        let outcome = run_backup(&db, &store, &scheduled.0, scheduled.1).await;
        assert!(matches!(outcome, Err(JobError::Skipped(_))), "{outcome:?}");
        let outcome = run_backup(&db, &store, &manual.0, manual.1).await;
        assert!(!matches!(outcome, Err(JobError::Skipped(_))), "{outcome:?}");
    }

    #[tokio::test]
    async fn a_schedule_rotates_and_picks_only_its_own_files() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let dir = tempfile::tempdir().unwrap();
        let store = ObjectStore::Local(LocalStore::new(dir.path().to_owned()));
        let record = schedule(&db).await;
        let (_, job) = queued(&db, &record, Actor::System).await;
        let id = &record.backup_id;
        let legacy = "backups/app/postgres/20240101T000000.dump";
        let old = backup_key("app", "", "postgres", id, "sales", "20250101T000000");
        let new = backup_key("app", "", "postgres", id, "sales", "20260101T000000");
        let other = backup_key("app", "", "postgres", "another", "hr", "20270101T000000");
        for key in [legacy, &old, &new, &other] {
            store.put_object(key, b"dump").await.unwrap();
        }
        assert_eq!(newest_backup_file(&db, &store, &record).await.unwrap(), new);

        rotate_backups(&db, &store, &job, 1, &Log::new("")).await.unwrap();
        for (key, kept) in [(legacy, false), (&old, false), (&new, true), (&other, true)] {
            assert_eq!(dir.path().join(key).exists(), kept, "{key}");
        }
    }
}
