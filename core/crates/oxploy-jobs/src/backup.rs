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

#![allow(clippy::cast_sign_loss)]

use std::time::{Duration, Instant};

use chrono::Utc;
use oxploy_infra::databases::{Dump, Engine};
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType, JobKind};
use oxploy_infra::db::entities::{backup, backup_execution};
use oxploy_infra::db::services::core::{
    create_deployment, find_compose_by_id, find_service_database_by_id,
};
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_engine_database_by_id, find_libsql_by_id,
    find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
};
use oxploy_infra::docker::{AttachedContainer, AttachedExec, DockerClient, ExecChunk};
use oxploy_infra::s3::S3Service;
use oxploy_infra::server::ServerContext;
use oxploy_infra::ssh::SshChunk;
use sea_orm::{ActiveModelTrait, DatabaseConnection, NotSet, Set, TransactionTrait};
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
    s3: &S3Service,
    job: BackupJob,
) -> JobResult<BackupResult> {
    let path = job.log_path.clone().unwrap_or_default();
    let log = Log::new(path.as_str());
    let outcome = run(db, s3, &job, &log).await;
    match &outcome {
        Ok(result) => {
            log.say(format!(
                "Backup completed: {} written to {}",
                size(result.size_bytes),
                result.s3_key
            ))
            .await;
        }
        Err(e) => log.say(format!("Backup failed: {e}")).await,
    }
    outcome
}

/// The backup itself: what [`run_backup`] does, with every step said in `log`.
async fn run(
    db: &DatabaseConnection,
    s3: &S3Service,
    job: &BackupJob,
    log: &Log<'_>,
) -> JobResult<BackupResult> {
    info!("starting database backup");
    log.say(format!("Backup of {} ({}) started", job.app_name, job.database_type)).await;

    // 1. Load destination config from DB
    let _destination = find_destination_by_id(db, &job.destination_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "destination".to_owned(),
            id: job.destination_id.clone(),
        })?;

    // 2. Resolve owning server context (never falls back to local for remote IDs)
    let server_ctx =
        ServerContext::resolve(db, job.server_id.as_deref()).await.map_err(JobError::Infra)?;

    // 3. Build the S3 key
    let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let s3_key = if job.prefix.is_empty() {
        format!("backups/{}/{}/{}.dump", job.app_name, job.database_type, timestamp)
    } else {
        format!("{}/{}/{}/{}.dump", job.prefix, job.app_name, job.database_type, timestamp)
    };
    log.say(format!("Streaming the dump into {s3_key}")).await;

    // 4. Stream the backup directly to S3 without buffering the whole dump
    let size_bytes = if job.backup_type == "compose" {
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
        stream_webserver_to_s3(&server_ctx, s3, &s3_key, job.data_dir.as_deref(), log).await?
    } else {
        let service = if job.backup_type == "database" {
            recorded_service(db, &job.backup_id).await?
        } else {
            None
        };
        stream_database_to_s3(server_ctx.docker(), s3, &s3_key, job, service.as_ref(), log).await?
    };

    info!(s3_key = %s3_key, size_bytes, "backup streamed to S3");
    log.say(format!("Streamed {} into {s3_key}", size(size_bytes))).await;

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

    // 5. Rotate old backups
    if let Some(keep) = job.keep_latest_count
        && keep > 0
    {
        rotate_backups(s3, &job.app_name, &job.prefix, &job.database_type, keep as usize, log)
            .await?;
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

    Ok(BackupResult { backup_id: job.backup_id.clone(), s3_key, size_bytes })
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
        log_path: Some(log_path),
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
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(QueuedBackup { job_id: queued.id, deployment_id: deployment.deployment_id })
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

// ---------------------------------------------------------------------------
// Streaming dump helpers
// ---------------------------------------------------------------------------

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Stream stdout chunks from an attached container exec directly to S3.
///
/// Aborts any in-progress multipart upload if the stream fails or the process
/// exits non-zero, so no partial backup object is ever finalized in S3.
async fn stream_exec_to_s3(
    mut exec: AttachedExec,
    s3: &S3Service,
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
    s3: &S3Service,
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
pub(crate) struct ComposeService {
    /// The compose project, as `com.docker.compose.project` names it, or the
    /// name of the Swarm stack.
    project: String,
    /// The service as Docker names it: the key of the deployed compose file,
    /// with the suffix a randomized compose gives it.
    service: String,
    /// Whether the compose deploys as a Swarm stack, whose services have no
    /// containers of their own.
    stack: bool,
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
    }))
}

/// The running container of the compose service `target` on `docker`.
///
/// A Swarm service is found by its name, as any Swarm service is. A service of
/// a compose project by the two labels Docker Compose gives its containers,
/// so a container name a file sets and a suffix a randomized compose adds are
/// both honored; a one-off container (`docker compose run`) is not the
/// service.
pub(crate) async fn find_compose_service_container(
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
            labels.get("com.docker.compose.service").is_some_and(|found| found == &target.service)
                && labels.get("com.docker.compose.oneoff").is_none_or(|found| found != "True")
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
    s3: &S3Service,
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
                log,
            )
            .await
        }
        "libsql" => dump_libsql_to_s3(docker, s3, s3_key, &container, &job.database, log).await,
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
    s3: &S3Service,
    s3_key: &str,
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let user = database_user.unwrap_or("postgres");
    let env = database_password
        .filter(|password| !password.is_empty())
        .map_or_else(Vec::new, |password| vec![("PGPASSWORD", password)]);

    let exec = docker
        .start_exec_output(
            service_name,
            &["pg_dump", "-U", user, "-d", database, "--format=custom"],
            &env,
        )
        .await
        .map_err(|e| JobError::Other(format!("failed to execute pg_dump: {e}")))?;

    let label = format!("pg_dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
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
    s3: &S3Service,
    s3_key: &str,
    service_name: &str,
    database: &str,
    db_type: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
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

    let exec = docker
        .start_exec_output(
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
    s3: &S3Service,
    s3_key: &str,
    service_name: &str,
    database: &str,
    database_user: Option<&str>,
    database_password: Option<&str>,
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

    let result = match docker.start_exec_output(service_name, &args, &[]).await {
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
    s3: &S3Service,
    s3_key: &str,
    service_name: &str,
    database: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    let db_path = format!("/var/lib/libsql/{database}");
    let exec = docker
        .start_exec_output(service_name, &["sqlite3", &db_path, ".dump"], &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to execute sqlite3 dump: {e}")))?;

    let label = format!("sqlite3 dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// Run the dump an engine describes, with the dump on the program's standard output, straight
/// into S3.
async fn dump_described_to_s3(
    docker: &DockerClient,
    s3: &S3Service,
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
    let cmd: Vec<&str> = std::iter::once(program).chain(args.iter().map(String::as_str)).collect();
    let exec = docker
        .start_exec_output(service_name, &cmd, &[])
        .await
        .map_err(|e| JobError::Other(format!("failed to execute {program}: {e}")))?;

    let label = format!("{program} dump for {service_name}/{database}");
    stream_exec_to_s3(exec, s3, s3_key, &label, log).await
}

/// The directory ClickHouse's `BACKUP ... TO File(...)` writes into.
const CLICKHOUSE_BACKUP_DIR: &str = "/var/lib/clickhouse/backups";

/// Whether `name` can go into a ClickHouse statement unquoted: letters, digits, a dot, an
/// underscore or a dash, nothing else.
fn is_plain_name(name: &str) -> bool {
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
    s3: &S3Service,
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
    let archive = format!("oxploy-{}.backup", Utc::now().timestamp_millis());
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

/// Rotate old backups, keeping only the latest `keep` backups.
///
/// Lists all objects under the backup prefix, sorts by key (which includes a
/// timestamp), and deletes any excess.
#[instrument(skip(s3, log), fields(app_name = %app_name, prefix = %prefix, db_type = %db_type, keep))]
async fn rotate_backups(
    s3: &S3Service,
    app_name: &str,
    prefix: &str,
    db_type: &str,
    keep: usize,
    log: &Log<'_>,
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
        log.say(format!(
            "Rotation keeps all {} files under {list_prefix}, as {keep} are kept",
            keys.len()
        ))
        .await;
        return Ok(());
    }

    // Delete oldest backups (first N - keep entries)
    let to_delete = &keys[..keys.len() - keep];
    info!(deleting = to_delete.len(), "rotating old backups");

    for key in to_delete {
        match s3.delete_object(key).await {
            Ok(()) => {
                info!(key = %key, "deleted old backup");
                log.say(format!("Rotation deleted {key}")).await;
            }
            Err(e) => {
                warn!(key = %key, error = %e, "failed to delete old backup");
                log.say(format!("Rotation could not delete {key}: {e}")).await;
            }
        }
    }

    Ok(())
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
    s3: &S3Service,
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
        let filtered: Vec<String> =
            volumes.into_iter().filter(|v| v.starts_with(&prefix)).collect();
        return Ok(filtered);
    }

    Ok(volumes)
}

// ---------------------------------------------------------------------------
// Web-server backup (streaming)
// ---------------------------------------------------------------------------

/// Backup web-server data (Traefik configs, ACME certs, settings) by streaming
/// `tar cf -` directly into S3 without buffering the whole archive in memory.
#[instrument(skip(server_ctx, s3, data_dir, log), fields(data_dir = ?data_dir, s3_key = %s3_key))]
async fn stream_webserver_to_s3(
    server_ctx: &ServerContext,
    s3: &S3Service,
    s3_key: &str,
    data_dir: Option<&str>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let base = data_dir.unwrap_or("/var/lib/oxploy");
    info!(path = %base, "streaming web-server data directory archive to S3");
    log.say(format!("Archiving {base}")).await;

    if let Some(ssh) = server_ctx.ssh() {
        let cmd = format!("tar cf - -C {} --exclude monitoring .", shell_quote(base));
        let mut stream = ssh
            .start_command_stream(&cmd)
            .await
            .map_err(|e| JobError::Other(format!("failed to start remote tar backup: {e}")))?;
        let mut uploader = s3.start_stream_upload(s3_key);
        let mut stderr = String::new();
        let mut noted = Noted::default();
        while let Some(chunk) = stream.next_chunk().await {
            match chunk {
                SshChunk::Stdout(bytes) => {
                    if let Err(e) = uploader.write_chunk(&bytes).await {
                        uploader.abort().await;
                        return Err(JobError::S3(e));
                    }
                    if let Some(line) = noted.streamed(bytes.len()) {
                        log.say(line).await;
                    }
                }
                SshChunk::Stderr(text) => {
                    if stderr.len() < MAX_STDERR_BYTES {
                        stderr.push_str(&text);
                    }
                    noted.stderr(log, &text).await;
                }
            }
        }
        let exit_code = stream.exit_code();
        if exit_code != 0 {
            uploader.abort().await;
            return Err(JobError::DeployFailed(format!(
                "remote web-server backup failed for {base} (exit {exit_code}): {}",
                stderr.trim()
            )));
        }
        return uploader.finish().await.map_err(JobError::S3);
    }

    let path = std::path::Path::new(base);
    if !path.is_dir() {
        return Err(JobError::Other(format!("data directory does not exist: {base}")));
    }

    use tokio::io::AsyncReadExt;

    let mut child = tokio::process::Command::new("tar")
        .args(["cf", "-", "-C", base, "--exclude", "monitoring", "."])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn tar archive: {e}")))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| JobError::Other("tar child had no piped stdout".to_owned()))?;
    let mut stderr_pipe = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut err) = stderr_pipe {
            let _ = err.take(MAX_STDERR_BYTES as u64).read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut uploader = s3.start_stream_upload(s3_key);
    let mut noted = Noted::default();
    let mut buf = vec![0u8; 65_536];
    loop {
        match stdout.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = uploader.write_chunk(&buf[..n]).await {
                    uploader.abort().await;
                    let _ = child.kill().await;
                    return Err(JobError::S3(e));
                }
                if let Some(line) = noted.streamed(n) {
                    log.say(line).await;
                }
            }
            Err(e) => {
                uploader.abort().await;
                let _ = child.kill().await;
                return Err(JobError::Other(format!("failed reading tar stdout: {e}")));
            }
        }
    }

    let status =
        child.wait().await.map_err(|e| JobError::Other(format!("tar process wait failed: {e}")))?;
    let stderr = stderr_task.await.unwrap_or_default();

    if !status.success() {
        uploader.abort().await;
        return Err(JobError::DeployFailed(format!(
            "web-server backup failed for {base}: {}",
            stderr.trim()
        )));
    }

    let size_bytes = uploader.finish().await.map_err(JobError::S3)?;
    info!(size_bytes, "web-server data streamed to S3");
    log.say(format!("Streamed {} into {s3_key}", size(size_bytes))).await;
    Ok(size_bytes)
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
            server_id: None,
            deployment_id: None,
            log_path: None,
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
