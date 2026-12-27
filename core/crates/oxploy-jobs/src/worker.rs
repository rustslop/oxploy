//! Queue worker pool and job dispatcher (P02.S03).
//!
//! Claims rows from the durable `job` table via [`crate::queue::Worker`] and
//! dispatches every [`JobKind`] to its executor. Credentials are resolved from
//! the database at execution time rather than stored in `job.payload`.
//!
//! The pool also holds the sweeper of [`crate::recovery`], which returns the
//! jobs of dead workers to the queue and removes the clone, the git key and
//! the registry login of the deploys no worker runs, and the staged dumps of
//! the imports that will never read them. When the server shuts down, the pool
//! stops claiming, lets the jobs that run finish for [`SHUTDOWN_GRACE`], and
//! then lets go of the rest, so they run again after the restart (P02.S06).

use std::sync::Arc;
use std::time::Duration;

use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_libsql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_mysql_by_id, find_postgres_by_id, find_redis_by_id,
};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::s3::{LocalStore, ObjectStore, S3Service};
use sea_orm::DatabaseConnection;
use tracing::{error, info, warn};

use crate::cancel::CancelScope;
use crate::job::{
    BackupJob, BuildJob, CleanupJob, ComposeDeployJob, DatabaseDeployJob, DatabaseImportJob,
    DatabaseRestoreType, DeployJob, ImportSource, ResourceTransferJob, RestoreJob,
    VolumeRestoreJob, WebServerRestoreJob,
};
use crate::queue::{JobHandler, JobOutput, Ran, Worker};
use crate::{
    JobError, JobResult, backup, build_resource, cleanup, db_deploy, db_import, dependencies,
    deploy, restore, secrets, supervision, transfer, wal_archive,
};

/// Default polling interval when the queue has no claimable jobs.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Default number of concurrent queue workers started by `oxploy serve`.
pub const DEFAULT_WORKER_COUNT: usize = 4;

/// How long a job that is running when the server is asked to stop gets to
/// finish under its worker. After that the worker lets it go, and it runs
/// again.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(30);

/// How much longer than the grace period the pool waits for a worker to let
/// go of a job, which takes a few writes to the database.
const RELEASE_SLACK: Duration = Duration::from_secs(10);

/// Dispatches claimed [`job::Model`] rows to their concrete executors.
#[derive(Clone)]
pub struct QueueDispatcher {
    docker: DockerClient,
    /// What a move of an application or a compose calls once its rows are
    /// switched, when the server gave one.
    moved: Option<Arc<dyn transfer::MoveFollowup>>,
}

impl std::fmt::Debug for QueueDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueDispatcher").finish_non_exhaustive()
    }
}

impl QueueDispatcher {
    /// Create a dispatcher backed by `docker`. A move of an application or a
    /// compose switches its rows and goes on: nothing follows them.
    #[must_use]
    pub const fn new(docker: DockerClient) -> Self {
        Self { docker, moved: None }
    }

    /// The same dispatcher, having a move of an application or a compose call
    /// `moved` once its rows are switched.
    #[must_use]
    pub fn with_move_followup(mut self, moved: Arc<dyn transfer::MoveFollowup>) -> Self {
        self.moved = Some(moved);
        self
    }
}

impl JobHandler for QueueDispatcher {
    /// The job, run on its own. Nothing asks it to stop, so its deploy is
    /// never given up.
    async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
        Box::pin(self.run_job(db, job, &CancelScope::new())).await
    }

    /// The job, run with the [`CancelScope`] its worker stops when the job is
    /// asked to stop. A deploy given up ends with [`JobError::Cancelled`].
    async fn run_with_cancel<'a>(
        &'a self,
        db: &'a DatabaseConnection,
        job: &'a job::Model,
        cancel: &'a CancelScope,
    ) -> JobResult<JobOutput> {
        Box::pin(self.run_job(db, job, cancel)).await
    }
}

impl QueueDispatcher {
    /// The job, and then what it leads to: a deploy that ended well queues
    /// the next service of the dependency cascade it carries (APP-022). That
    /// is a deploy of its own, so a failure to queue it neither fails nor
    /// undoes the one that ran.
    async fn run_job(
        &self,
        db: &DatabaseConnection,
        job: &job::Model,
        cancel: &CancelScope,
    ) -> JobResult<JobOutput> {
        let result = Box::pin(self.run_kind(db, job, cancel)).await;
        if result.is_ok()
            && let Err(e) = dependencies::continue_cascade(db, job).await
        {
            dependencies::report_cascade_failure(job, &e);
        }
        result
    }

    async fn run_kind(
        &self,
        db: &DatabaseConnection,
        job: &job::Model,
        cancel: &CancelScope,
    ) -> JobResult<JobOutput> {
        match job.kind {
            JobKind::Deploy => {
                let mut payload: DeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid deploy payload: {e}")))?;
                // Rehydrate build_secrets from the application row if omitted from the payload.
                // Not for a preview of a pull request whose author is no
                // collaborator: its build runs code of anyone's, so it gets no
                // production build secret (PRV-015).
                if payload.build_secrets.is_none()
                    && !payload.is_public_pull_request
                    && let Ok(Some(app)) = oxploy_infra::db::services::core::find_application_by_id(
                        db,
                        &payload.application_id,
                    )
                    .await
                {
                    payload.build_secrets = app.build_secrets;
                }
                if payload.is_preview {
                    Ok(output(deploy::run_preview_deploy(db, payload, cancel).await?)?)
                } else {
                    Ok(output(
                        Box::pin(deploy::run_application_deploy(db, payload, cancel)).await?,
                    )?)
                }
            }
            JobKind::ComposeDeploy => {
                let payload: ComposeDeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid compose_deploy payload: {e}")))?;
                Ok(output(Box::pin(deploy::run_compose_deploy(db, payload, cancel)).await?)?)
            }
            JobKind::DatabaseDeploy => {
                let payload: DatabaseDeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid database_deploy payload: {e}"))
                    })?;
                db_deploy::run_database_deploy(db, payload).await?;
                Ok(JobOutput::Null)
            }
            JobKind::Backup => {
                let mut payload: BackupJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid backup payload: {e}")))?;
                let s3 = match build_store_for_destination(
                    db,
                    &payload.destination_id,
                    payload.data_dir.as_deref(),
                )
                .await
                {
                    Ok(store) => store,
                    Err(JobError::S3(e)) => {
                        crate::backup_safety::mark_destination_unusable(
                            db,
                            &payload.destination_id,
                            &e.to_string(),
                        )
                        .await;
                        return Err(JobError::S3(e));
                    }
                    Err(e) => return Err(e),
                };
                // A job that archives one volume names a `volume_backup` row, not a `backup` row, so it has no database target to resolve (P08.S02).
                if payload.backup_type != backup::VOLUME_BACKUP_TYPE
                    && (payload.database_user.is_none()
                        || payload.database_password.is_none()
                        || payload.server_id.is_none())
                    && let Some(resolved) = resolve_backup_target(db, &payload.backup_id).await?
                {
                    if let Some(user) = resolved.user {
                        payload.database_user.get_or_insert(user);
                    }
                    if let Some(password) = resolved.password {
                        payload.database_password.get_or_insert(password);
                    }
                    if payload.server_id.is_none() {
                        payload.server_id = resolved.server_id;
                    }
                }
                Ok(output(Box::pin(backup::run_backup(db, &s3, &job.id, payload)).await?)?)
            }
            JobKind::Restore => {
                let mut payload: RestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid restore payload: {e}")))?;
                let s3 = build_store_for_destination(
                    db,
                    &payload.destination_id,
                    payload.data_dir.as_deref(),
                )
                .await?;
                if payload.database_password.is_empty() || payload.server_id.is_none() {
                    let (password, server_id) =
                        resolve_restore_target(db, &payload.backup_id, &payload.database_type)
                            .await?;
                    if payload.database_password.is_empty() {
                        payload.database_password = password.unwrap_or_default();
                    }
                    if payload.server_id.is_none() {
                        payload.server_id = server_id;
                    }
                }
                Ok(output(Box::pin(restore::run_restore(db, &s3, payload)).await?)?)
            }
            JobKind::VolumeRestore => {
                let mut payload: VolumeRestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid volume_restore payload: {e}")))?;
                let s3 = build_store_for_destination(
                    db,
                    &payload.destination_id,
                    payload.data_dir.as_deref(),
                )
                .await?;
                if payload.server_id.is_none()
                    && let Some(resolved) = resolve_backup_target(db, &payload.backup_id).await?
                {
                    payload.server_id = resolved.server_id;
                }
                Ok(output(restore::run_volume_restore(db, &s3, payload).await?)?)
            }
            JobKind::WebServerRestore => {
                let payload: WebServerRestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid web_server_restore payload: {e}"))
                    })?;
                let s3 = build_store_for_destination(
                    db,
                    &payload.destination_id,
                    Some(payload.data_dir.as_str()),
                )
                .await?;
                Ok(output(restore::run_webserver_restore(db, &s3, payload).await?)?)
            }
            JobKind::Cleanup => {
                let payload: CleanupJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid cleanup payload: {e}")))?;
                Ok(output(
                    cleanup::run_cleanup_for_job(db, &self.docker, Some(&job.id), payload).await?,
                )?)
            }
            JobKind::ResourceTransfer => {
                let payload: ResourceTransferJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid resource_transfer payload: {e}"))
                    })?;
                Ok(output(
                    Box::pin(transfer::run_resource_transfer(
                        db,
                        payload,
                        cancel,
                        self.moved.as_deref(),
                    ))
                    .await?,
                )?)
            }
            JobKind::Build => {
                let payload: BuildJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid build payload: {e}")))?;
                Ok(output(
                    Box::pin(build_resource::run_build(db, &job.id, payload, job.attempt, cancel))
                        .await?,
                )?)
            }
            JobKind::ProxyUpgrade => {
                let payload: crate::proxy_ops::ProxyUpgradeJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid proxy_upgrade payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::proxy_ops::run_upgrade(db, &job.id, &payload)).await?)?)
            }
            JobKind::ProxyReconcile => {
                let payload: crate::proxy_reconcile::ProxyReconcileJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid proxy_reconcile payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::proxy_reconcile::run(db, &payload)).await?)?)
            }
            JobKind::ServerUpdate => {
                let payload: crate::server_patching::ServerUpdateJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid server_update payload: {e}"))
                    })?;
                Ok(output(
                    Box::pin(crate::server_patching::run_update(db, &job.id, &payload)).await?,
                )?)
            }
            JobKind::ServerReboot => {
                let payload: crate::server_patching::ServerRebootJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid server_reboot payload: {e}"))
                    })?;
                Ok(output(
                    Box::pin(crate::server_patching::run_reboot(db, &job.id, &payload)).await?,
                )?)
            }
            JobKind::CloudProvision => {
                let payload: crate::cloud_provision::CloudProvisionJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid cloud_provision payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::cloud_provision::run(db, &job.id, &payload)).await?)?)
            }
            JobKind::ServerTransfer => {
                let payload: crate::server_transfer::ServerTransferJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid server_transfer payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::server_transfer::run(db, &job.id, &payload)).await?)?)
            }
            JobKind::AutomationProcedure => {
                let payload: crate::automation::ProcedureJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid automation_procedure payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::automation::run_procedure(db, payload, cancel)).await?)?)
            }
            JobKind::AutomationAction => {
                let payload: crate::automation::ActionJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid automation_action payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::automation::run_action_job(db, payload, cancel)).await?)?)
            }
            JobKind::AutomationRepo => {
                let payload: crate::automation::RepoJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid automation_repo payload: {e}"))
                    })?;
                Ok(output(Box::pin(crate::automation::run_repo_job(db, payload, cancel)).await?)?)
            }
            JobKind::AutomationSync => {
                let payload: crate::automation_sync::SyncJob =
                    serde_json::from_value(job.payload.clone()).map_err(|e| {
                        JobError::Other(format!("invalid automation_sync payload: {e}"))
                    })?;
                Ok(output(
                    Box::pin(crate::automation_sync::run_sync_job(
                        db,
                        payload,
                        job.actor_id.as_deref(),
                    ))
                    .await?,
                )?)
            }
            JobKind::DatabaseImport => {
                let payload: DatabaseImportJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid database_import payload: {e}"))
                    })?;
                // The client of the destination is built here, as for a restore: its
                // credentials stay in the worker and out of the payload.
                let s3 = match &payload.source {
                    ImportSource::S3 { destination_id, .. } => {
                        Some(build_s3_for_destination(db, destination_id).await?)
                    }
                    ImportSource::Upload { .. } => None,
                };
                Ok(output(db_import::run_database_import(db, s3.as_ref(), payload, cancel).await?)?)
            }
        }
    }
}

/// What a handler produced, as the `result` column keeps it.
fn output<T: serde::Serialize>(produced: T) -> JobResult<JobOutput> {
    serde_json::to_value(produced)
        .map_err(|e| JobError::Other(format!("the job's result could not be encoded: {e}")))
}

/// The store a backup or restore reads and writes: the S3 destination it
/// names, or the local disk under the data directory when it names none
/// (a local-only backup, P08.S03, BAK-016).
pub(crate) async fn build_store_for_destination(
    db: &DatabaseConnection,
    destination_id: &str,
    data_dir: Option<&str>,
) -> JobResult<ObjectStore> {
    if destination_id.is_empty() {
        let root = data_dir.unwrap_or("/var/lib/oxploy");
        return Ok(ObjectStore::Local(LocalStore::new(
            std::path::PathBuf::from(root).join("local-backups"),
        )));
    }
    Ok(ObjectStore::S3(build_s3_for_destination(db, destination_id).await?))
}

pub(crate) async fn build_s3_for_destination(
    db: &DatabaseConnection,
    destination_id: &str,
) -> JobResult<S3Service> {
    let dest = find_destination_by_id(db, destination_id).await?.ok_or_else(|| {
        JobError::NotFound { resource_type: "destination".into(), id: destination_id.to_owned() }
    })?;
    let access_key = secrets::decrypt_stored(&dest.access_key)
        .map_err(|e| JobError::Other(format!("failed to decrypt destination access key: {e}")))?;
    let secret_key = secrets::decrypt_stored(&dest.secret_access_key)
        .map_err(|e| JobError::Other(format!("failed to decrypt destination secret key: {e}")))?;
    S3Service::for_destination(&dest, &access_key, &secret_key).await.map_err(JobError::S3)
}

pub(crate) struct ResolvedBackupTarget {
    pub(crate) user: Option<String>,
    pub(crate) password: Option<String>,
    pub(crate) server_id: Option<String>,
}

/// Resolve the database credentials and owning `server_id` for a `backup` row.
///
/// A dump runs as a user with that user's own password (JOB-027): as the
/// application user of the row for every engine but MySQL, whose dump runs as
/// `root` with `database_root_password`, the user its restore runs as
/// (`restore_mysql`). Compose backups carry no DB credentials but still resolve
/// their owning compose `server_id`.
pub(crate) async fn resolve_backup_target(
    db: &DatabaseConnection,
    backup_id: &str,
) -> JobResult<Option<ResolvedBackupTarget>> {
    fn decrypted(stored: &str) -> JobResult<String> {
        secrets::decrypt_stored(stored).map_err(|e| JobError::Other(e.to_string()))
    }

    let Some(record) = find_backup_by_id(db, backup_id).await? else {
        return Ok(None);
    };
    if let Some(id) = record.postgres_id.as_deref()
        && let Some(pg) = find_postgres_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: Some(pg.database_user),
            password: Some(decrypted(&pg.database_password)?),
            server_id: pg.server_id,
        }));
    }
    if let Some(id) = record.mysql_id.as_deref()
        && let Some(m) = find_mysql_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: Some("root".to_owned()),
            password: Some(decrypted(&m.database_root_password)?),
            server_id: m.server_id,
        }));
    }
    if let Some(id) = record.mariadb_id.as_deref()
        && let Some(m) = find_mariadb_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: Some(m.database_user),
            password: Some(decrypted(&m.database_password)?),
            server_id: m.server_id,
        }));
    }
    if let Some(id) = record.mongo_id.as_deref()
        && let Some(m) = find_mongo_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: Some(m.database_user),
            password: Some(decrypted(&m.database_password)?),
            server_id: m.server_id,
        }));
    }
    if let Some(id) = record.libsql_id.as_deref()
        && let Some(l) = find_libsql_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: Some(l.database_user),
            password: Some(decrypted(&l.database_password)?),
            server_id: l.server_id,
        }));
    }
    // A database service of a compose (P06.S05) keeps the user and the password its
    // compose file names on the row recorded for it, and runs on the compose's server.
    if let Some(id) = record.service_database_id.as_deref()
        && let Some(recorded) =
            oxploy_infra::db::services::core::find_service_database_by_id(db, id).await?
        && let Some(compose) =
            oxploy_infra::db::services::core::find_compose_by_id(db, &recorded.compose_id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: recorded.database_user,
            password: match recorded.database_password.as_deref() {
                Some(stored) => Some(decrypted(stored)?),
                None => None,
            },
            server_id: compose.server_id,
        }));
    }
    if let Some(id) = record.compose_id.as_deref()
        && let Some(c) = oxploy_infra::db::services::core::find_compose_by_id(db, id).await?
    {
        return Ok(Some(ResolvedBackupTarget {
            user: None,
            password: None,
            server_id: c.server_id,
        }));
    }
    // A PostGIS or TimescaleDB database keeps its row in `engine_database` (P07.S06), and its
    // `pg_dump` runs as the row's user with that user's password. The ClickHouse client reads the
    // container's own `CLICKHOUSE_USER` and `CLICKHOUSE_PASSWORD` and `sqlite3` reads no
    // credentials, so nothing is resolved for those rows, as before.
    if let Some(id) = record.engine_database_id.as_deref()
        && let Some(row) =
            oxploy_infra::db::services::infra::find_engine_database_by_id(db, id).await?
        && matches!(row.engine.as_str(), "postgis" | "timescaledb")
    {
        return Ok(Some(ResolvedBackupTarget {
            user: row.database_user,
            password: Some(decrypted(&row.database_password)?),
            server_id: row.server_id,
        }));
    }
    Ok(None)
}

async fn resolve_restore_target(
    db: &DatabaseConnection,
    backup_id: &str,
    db_type: &DatabaseRestoreType,
) -> JobResult<(Option<String>, Option<String>)> {
    // A ClickHouse or a SQLite database keeps its row in `engine_database`, which resolves
    // nothing for a backup (P08.S07): a restore of either reads the row's password and
    // server here, as an import reads them.
    if matches!(db_type, DatabaseRestoreType::Clickhouse | DatabaseRestoreType::Sqlite)
        && let Some(record) = find_backup_by_id(db, backup_id).await?
        && let Some(id) = record.engine_database_id.as_deref()
        && let Some(row) =
            oxploy_infra::db::services::infra::find_engine_database_by_id(db, id).await?
    {
        let password = secrets::decrypt_stored(&row.database_password)
            .map_err(|e| JobError::Other(e.to_string()))?;
        return Ok((Some(password), row.server_id));
    }
    if let Some(resolved) = resolve_backup_target(db, backup_id).await? {
        return Ok((resolved.password, resolved.server_id));
    }
    if matches!(db_type, DatabaseRestoreType::Redis)
        && let Some(record) = find_backup_by_id(db, backup_id).await?
        && let Some(id) = record.postgres_id.as_deref()
        && let Some(r) = find_redis_by_id(db, id).await?
    {
        let password = secrets::decrypt_stored(&r.database_password)
            .map_err(|e| JobError::Other(e.to_string()))?;
        return Ok((Some(password), r.server_id));
    }
    Ok((None, None))
}

/// What became of the worker pool when the server shut it down.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stopped {
    /// The jobs that finished under their worker while the server waited.
    pub finished: usize,
    /// The jobs a worker let go of at the deadline, so they run again.
    pub released: usize,
    /// The workers that had not stopped when the pool gave up waiting. A job
    /// one of them held stays `running` until
    /// [`recovery`](crate::recovery) finds its heartbeat stale.
    pub stuck: usize,
}

/// Stops the workers of a [`WorkerPool`] from anywhere: the handle the
/// server's shutdown signal holds, while the pool itself is waited for.
#[derive(Debug, Clone)]
pub struct Stopper(Arc<tokio::sync::watch::Sender<bool>>);

impl Stopper {
    /// [`WorkerPool::begin_shutdown`].
    pub fn stop(&self) {
        self.0.send_replace(true);
    }
}

/// How often the WAL the servers archived is shipped to the destinations
/// (P08.S05).
const WAL_SHIP_INTERVAL: Duration = Duration::from_secs(30);

/// The worker pool of one server.
///
/// It holds the workers that claim and run jobs, the sweeper that returns the
/// jobs of dead workers to the queue, and the shipper that puts the WAL the
/// PostgreSQL servers archived into their destinations (P08.S05).
///
/// The sweeper also removes what the deploys no worker runs left under the
/// temp dir, and the dumps the imports that ended left under `data_dir`.
///
/// While the server runs, [`begin_shutdown`](WorkerPool::begin_shutdown) makes
/// every worker stop claiming and starts the grace period of the job it is
/// running, and [`finish`](WorkerPool::finish) waits for them and lets go of
/// what is left.
#[derive(Debug)]
pub struct WorkerPool {
    workers: Vec<tokio::task::JoinHandle<(usize, usize)>>,
    sweeper: tokio::task::JoinHandle<()>,
    shipper: tokio::task::JoinHandle<()>,
    stopping: Arc<tokio::sync::watch::Sender<bool>>,
}

impl WorkerPool {
    /// Start `worker_count` queue workers and one sweeper. A `worker_count`
    /// of zero starts one worker. The sweeper looks under `data_dir`, the data
    /// directory of this server, for what the jobs that ended left.
    ///
    /// A move of an application or a compose calls `moved` once its rows are
    /// switched, to see to what needs more than the database: the records of
    /// the domains of what moved at its DNS providers (DNS-014).
    #[must_use]
    pub fn spawn(
        db: &DatabaseConnection,
        docker: DockerClient,
        worker_count: usize,
        data_dir: &str,
        moved: Arc<dyn transfer::MoveFollowup>,
    ) -> Self {
        let count = worker_count.max(1);
        let dispatcher = Arc::new(QueueDispatcher::new(docker).with_move_followup(moved));
        let pid = std::process::id();
        // `false` while the server runs, `true` once it is shutting down.
        let (stopping, signal) = tokio::sync::watch::channel(false);
        let mut workers = Vec::with_capacity(count);
        for idx in 0..count {
            let worker_id = format!("worker-{pid}-{idx}");
            let db = db.clone();
            let job_runner = Arc::clone(&dispatcher);
            let signal = signal.clone();
            workers.push(tokio::spawn(async move {
                supervision::restarting("queue worker", || {
                    run_loop(
                        Worker::new(db.clone(), worker_id.clone()),
                        worker_id.clone(),
                        Arc::clone(&job_runner),
                        signal.clone(),
                    )
                })
                .await
            }));
        }
        let sweeper_db = db.clone();
        let data_dir = data_dir.to_owned();
        let sweeper_signal = signal.clone();
        let sweeper = tokio::spawn(async move {
            Box::pin(supervision::restarting("dead job sweeper", || {
                sweep_loop(sweeper_db.clone(), data_dir.clone(), sweeper_signal.clone())
            }))
            .await;
        });
        let shipper_db = db.clone();
        let shipper_signal = signal.clone();
        let shipper = tokio::spawn(async move {
            Box::pin(supervision::restarting("WAL shipper", || {
                ship_loop(shipper_db.clone(), shipper_signal.clone())
            }))
            .await;
        });
        let restart_db = db.clone();
        let restart_signal = signal;
        tokio::spawn(async move {
            Box::pin(supervision::restarting("database restart policy", || {
                crate::db_restart::reconcile_until_done(restart_db.clone(), restart_signal.clone())
            }))
            .await;
        });
        warn!(worker_count = count, "queue worker pool spawned");
        Self { workers, sweeper, shipper, stopping: Arc::new(stopping) }
    }

    /// A handle that stops the pool from elsewhere.
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.stopping))
    }

    /// Stop claiming from now on, and start the grace period of every job a
    /// worker is running.
    pub fn begin_shutdown(&self) {
        self.stopping.send_replace(true);
    }

    /// Wait for the workers to stop, and say what became of their jobs.
    ///
    /// Call it after [`begin_shutdown`](Self::begin_shutdown). Every worker
    /// that holds a job lets it go once the grace period it was given is over,
    /// and the pool gives each worker [`RELEASE_SLACK`] more to do so. A worker
    /// that has not stopped by then is aborted, and counted as `stuck`.
    pub async fn finish(mut self, grace: Duration) -> Stopped {
        self.begin_shutdown();
        let deadline = tokio::time::Instant::now() + grace + RELEASE_SLACK;
        let mut stopped = Stopped::default();
        for worker in &mut self.workers {
            match tokio::time::timeout_at(deadline, &mut *worker).await {
                Ok(Ok((finished, released))) => {
                    stopped.finished += finished;
                    stopped.released += released;
                }
                Ok(Err(e)) => error!(error = %e, "a queue worker ended with a panic"),
                Err(_) => {
                    worker.abort();
                    stopped.stuck += 1;
                }
            }
        }
        if tokio::time::timeout_at(deadline, &mut self.sweeper).await.is_err() {
            self.sweeper.abort();
        }
        if tokio::time::timeout_at(deadline, &mut self.shipper).await.is_err() {
            self.shipper.abort();
        }
        stopped
    }
}

async fn sweep_loop(
    db: DatabaseConnection,
    data_dir: String,
    mut signal: tokio::sync::watch::Receiver<bool>,
) {
    while !*signal.borrow() {
        tokio::select! {
            // A sleep dropped midway only delays the next look.
            () = tokio::time::sleep(crate::recovery::SWEEP_INTERVAL) => {
                if let Err(e) = crate::recovery::sweep(&db, &data_dir).await {
                    error!(error = %e, "the jobs of dead workers could not be looked for; they are looked for again");
                }
            }
            // Reading the channel, which holds no state that a drop could lose.
            _ = signal.changed() => break,
        }
    }
}

async fn ship_loop(db: DatabaseConnection, mut signal: tokio::sync::watch::Receiver<bool>) {
    while !*signal.borrow() {
        tokio::select! {
            // A sleep dropped midway only delays the next pass, which starts at once.
            () = tokio::time::sleep(WAL_SHIP_INTERVAL) => wal_archive::ship_all(&db).await,
            // Reading the channel, which holds no state that a drop could lose.
            _ = signal.changed() => break,
        }
    }
}

/// Run claimed jobs until the server begins shutting down.
///
/// Returns how many jobs finished, and how many the worker let go of.
async fn run_loop(
    worker: Worker,
    worker_id: String,
    job_runner: Arc<QueueDispatcher>,
    mut signal: tokio::sync::watch::Receiver<bool>,
) -> (usize, usize) {
    info!(worker_id = %worker_id, "queue worker started");
    let (mut finished, mut released) = (0, 0);
    loop {
        // The guard is dropped at the end of this statement, before any await.
        let stopping = *signal.borrow();
        if stopping {
            break;
        }
        let deadline = async {
            // Resolves at once when the stop came in since the last look.
            let _ = signal.changed().await;
            tokio::time::sleep(SHUTDOWN_GRACE).await;
        };
        match Box::pin(worker.run_next_releasable(job_runner.as_ref(), deadline)).await {
            Ok(Some(Ran::Finished(row))) => {
                finished += 1;
                if matches!(row.status, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled)
                {
                    info!(
                        worker_id = %worker_id,
                        job_id = %row.id,
                        kind = %row.kind,
                        status = %row.status,
                        "queue job finished"
                    );
                } else {
                    info!(
                        worker_id = %worker_id,
                        job_id = %row.id,
                        status = %row.status,
                        "the job was taken from this worker while it ran; recovery has it"
                    );
                }
            }
            Ok(Some(Ran::Released(Some(row)))) => {
                released += 1;
                warn!(
                    worker_id = %worker_id,
                    job_id = %row.id,
                    kind = %row.kind,
                    status = %row.status,
                    "the grace period of the job ended; the worker let it go"
                );
            }
            Ok(Some(Ran::Released(None))) => {}
            Ok(None) => {
                tokio::time::sleep(IDLE_POLL_INTERVAL).await;
            }
            Err(e) => {
                error!(worker_id = %worker_id, error = %e, "queue worker error");
                tokio::time::sleep(IDLE_POLL_INTERVAL).await;
            }
        }
    }
    (finished, released)
}
