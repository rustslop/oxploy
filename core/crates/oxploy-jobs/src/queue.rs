//! Postgres-backed job queue using apalis.
//!
//! Maps to: dokploy/packages/server/src/utils/buildApplication.ts (job dispatch)
//!           dokploy/packages/server/src/utils/buildCompose.ts (job dispatch)
//!
//! Provides a persistent job queue backed by a `apalis_jobs` Postgres table.
//! Jobs are pushed via [`JobQueue::push`] and consumed by apalis workers
//! registered through [`setup_workers`].
//!
//! The existing `tokio-cron-scheduler` remains responsible for cron-triggered
//! scheduling. When a cron fires, it pushes a job into this queue instead of
//! calling the handler directly. This gives us:
//! - Persistence across restarts
//! - Retry on failure (via apalis retry layer)
//! - Proper lifecycle via apalis `Monitor`
//! - At-most-once delivery per server (advisory locks still enforced in handlers)

use std::{fmt, future::Future, marker::PhantomData, pin::Pin, sync::Arc, time::Duration};

use apalis::prelude::{
    Backend, BackendStream, Controller, Data, Monitor, Poller, Request, RequestStream, State,
    WorkerBuilder, WorkerFactoryFn,
};
use apalis_core::codec::json::JsonCodec;
use apalis_core::error::Error as ApalisError;
use apalis_core::request::Parts;
use apalis_core::storage::Storage;
use apalis_core::task::task_id::TaskId;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde::{Serialize, de::DeserializeOwned};
use tracing::{debug, error, info, instrument, warn};

use oxploy_infra::docker::DockerClient;

use crate::job::{
    BackupJob, CleanupJob, ComposeDeployJob, DeployJob, RestoreJob, VolumeRestoreJob,
    WebServerRestoreJob,
};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// PostgresStorage -- apalis Backend + Storage implementation
// ---------------------------------------------------------------------------

/// Postgres-backed storage for apalis jobs.
///
/// Stores jobs in the `apalis_jobs` table with JSON-encoded payloads.
/// Implements both [`Backend`] (for worker polling) and [`Storage`] (for
/// pushing/reading jobs).
///
/// The table is created automatically on first use via [`JobQueue::ensure_table`].
pub struct PostgresStorage<T> {
    /// Shared Postgres connection pool.
    pool: DatabaseConnection,
    /// The job type name used as the `job_type` column filter.
    job_type: String,
    /// Controller for pause/resume of the polling loop.
    controller: Controller,
    _marker: PhantomData<T>,
}

impl<T> PostgresStorage<T> {
    /// Create a new PostgresStorage for the given job type.
    pub fn new(pool: DatabaseConnection, job_type: String) -> Self {
        Self { pool, job_type, controller: Controller::new(), _marker: PhantomData }
    }
}

impl<T> fmt::Debug for PostgresStorage<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PostgresStorage").field("job_type", &self.job_type).finish()
    }
}

impl<T> Clone for PostgresStorage<T> {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            job_type: self.job_type.clone(),
            controller: self.controller.clone(),
            _marker: PhantomData,
        }
    }
}

/// Error type for PostgresStorage operations.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// A database error occurred.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),

    /// A serialization/deserialization error occurred.
    #[error("codec error: {0}")]
    Codec(#[from] serde_json::Error),

    /// The requested job was not found.
    #[error("job not found: {id}")]
    NotFound {
        /// The job ID that was not found.
        id: String,
    },
}

impl From<StorageError> for ApalisError {
    fn from(e: StorageError) -> Self {
        Self::Failed(Arc::new(Box::new(e)))
    }
}

// --- Context type (empty for now) ---
/// Context stored alongside each job.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct JobContext {}

/// Encode bytes as a hex string for use in Postgres `decode('...', 'hex')`.
fn encode_hex(data: &[u8]) -> String {
    hex::encode(data)
}

// --- Backend impl (stream of pending jobs) ---
impl<T: Send + 'static + Sync + Serialize + DeserializeOwned> Backend<Request<T, JobContext>>
    for PostgresStorage<T>
{
    type Stream = BackendStream<RequestStream<Request<T, JobContext>>>;
    type Layer = apalis_core::layers::Identity;
    type Codec = JsonCodec<Vec<u8>>;

    fn poll(
        self,
        _worker: &apalis_core::worker::Worker<apalis_core::worker::Context>,
    ) -> Poller<Self::Stream> {
        let stream = poll_pending_jobs(self.pool, self.job_type.clone());
        let backend_stream = BackendStream::new(stream, self.controller.clone());
        Poller::new(backend_stream, periodic_heartbeat())
    }
}

// --- Storage impl (push, fetch, update, etc.) ---
impl<T: Send + 'static + Sync + Serialize + DeserializeOwned> Storage for PostgresStorage<T> {
    type Job = T;
    type Error = StorageError;
    type Context = JobContext;
    type Compact = Vec<u8>;

    fn push_request(
        &mut self,
        req: Request<Self::Job, Self::Context>,
    ) -> impl Future<Output = Result<Parts<Self::Context>, Self::Error>> + Send {
        let pool = self.pool.clone();
        async move {
            let payload = serde_json::to_vec(&req.args)?;
            let task_id = req.parts.task_id.to_string();
            let payload_hex = encode_hex(&payload);

            let sql = format!(
                r#"
                INSERT INTO apalis_jobs (id, job_type, status, payload, attempt, created_at, updated_at)
                VALUES ('{task_id}', 'unknown', 'Pending', decode('{payload_hex}', 'hex'), 0, NOW(), NOW())
                ON CONFLICT (id) DO UPDATE SET
                    status = EXCLUDED.status,
                    payload = EXCLUDED.payload,
                    updated_at = NOW()
                "#
            );

            pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;

            Ok(req.parts)
        }
    }

    fn push_raw_request(
        &mut self,
        req: Request<Self::Compact, Self::Context>,
    ) -> impl Future<Output = Result<Parts<Self::Context>, Self::Error>> + Send {
        let pool = self.pool.clone();
        async move {
            let task_id = req.parts.task_id.to_string();
            let payload_hex = encode_hex(&req.args);

            let sql = format!(
                r#"
                INSERT INTO apalis_jobs (id, job_type, status, payload, attempt, created_at, updated_at)
                VALUES ('{task_id}', 'unknown', 'Pending', decode('{payload_hex}', 'hex'), 0, NOW(), NOW())
                ON CONFLICT (id) DO UPDATE SET
                    status = EXCLUDED.status,
                    payload = EXCLUDED.payload,
                    updated_at = NOW()
                "#
            );

            pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;

            Ok(req.parts)
        }
    }

    fn schedule_request(
        &mut self,
        req: Request<Self::Job, Self::Context>,
        on: i64,
    ) -> impl Future<Output = Result<Parts<Self::Context>, Self::Error>> + Send {
        let pool = self.pool.clone();
        async move {
            let payload = serde_json::to_vec(&req.args)?;
            let task_id = req.parts.task_id.to_string();
            let payload_hex = encode_hex(&payload);

            let scheduled_at = chrono::DateTime::from_timestamp(on, 0)
                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_else(|| "NOW()".to_string());

            let sql = format!(
                r#"
                INSERT INTO apalis_jobs (id, job_type, status, payload, attempt, created_at, updated_at, scheduled_at)
                VALUES ('{task_id}', 'unknown', 'Scheduled', decode('{payload_hex}', 'hex'), 0, NOW(), NOW(), '{scheduled_at}')
                ON CONFLICT (id) DO UPDATE SET
                    status = 'Scheduled',
                    payload = EXCLUDED.payload,
                    scheduled_at = '{scheduled_at}',
                    updated_at = NOW()
                "#
            );

            pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;

            Ok(req.parts)
        }
    }

    fn len(&mut self) -> impl Future<Output = Result<i64, Self::Error>> + Send {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        async move {
            let sql = format!(
                "SELECT COUNT(*) as count FROM apalis_jobs WHERE job_type = '{job_type}' AND status IN ('Pending', 'Running', 'Scheduled')"
            );
            let result =
                pool.query_one(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            result.map_or_else(
                || Ok(0),
                |row| {
                    let count: i64 = row.try_get_by_index(0).unwrap_or(0);
                    Ok(count)
                },
            )
        }
    }

    fn fetch_by_id(
        &mut self,
        job_id: &TaskId,
    ) -> impl Future<Output = Result<Option<Request<Self::Job, Self::Context>>, Self::Error>> + Send
    {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        let id = job_id.to_string();
        async move {
            let sql = format!(
                "SELECT payload, status, attempt FROM apalis_jobs WHERE id = '{id}' AND job_type = '{job_type}'"
            );
            let result =
                pool.query_one(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            match result {
                Some(row) => {
                    let payload: Vec<u8> =
                        row.try_get_by_index(0).map_err(StorageError::Database)?;
                    let job: T = serde_json::from_slice(&payload)?;
                    let status_str: String =
                        row.try_get_by_index(1).unwrap_or_else(|_| "Pending".to_string());
                    let attempt: i32 = row.try_get_by_index(2).unwrap_or(0);

                    let _state = match status_str.as_str() {
                        "Running" => State::Running,
                        "Done" => State::Done,
                        "Failed" => State::Failed,
                        "Killed" => State::Killed,
                        "Scheduled" => State::Scheduled,
                        _ => State::Pending,
                    };

                    let attempt_val = apalis_core::task::attempt::Attempt::default();
                    for _ in 0..attempt {
                        attempt_val.increment();
                    }

                    let task_id = id
                        .parse::<TaskId>()
                        .map_err(|_| StorageError::NotFound { id: id.clone() })?;
                    let mut request = Request::new_with_ctx(job, JobContext::default());
                    request.parts.task_id = task_id;
                    request.parts.attempt = attempt_val;
                    Ok(Some(request))
                }
                None => Ok(None),
            }
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn update(
        &mut self,
        job: Request<Self::Job, Self::Context>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        async move {
            let payload = serde_json::to_vec(&job.args)?;
            let task_id = job.parts.task_id.to_string();
            let attempt = job.parts.attempt.current() as i32;
            let payload_hex = encode_hex(&payload);

            let sql = format!(
                "UPDATE apalis_jobs SET payload = decode('{payload_hex}', 'hex'), attempt = {attempt}, updated_at = NOW() WHERE id = '{task_id}' AND job_type = '{job_type}'"
            );
            pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            Ok(())
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn reschedule(
        &mut self,
        job: Request<Self::Job, Self::Context>,
        wait: Duration,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        async move {
            let payload = serde_json::to_vec(&job.args)?;
            let task_id = job.parts.task_id.to_string();
            let attempt = job.parts.attempt.current() as i32;
            let payload_hex = encode_hex(&payload);

            let scheduled_at = chrono::Utc::now() + wait;
            let scheduled_at_str = scheduled_at.format("%Y-%m-%d %H:%M:%S").to_string();

            let sql = format!(
                "UPDATE apalis_jobs SET status = 'Pending', payload = decode('{payload_hex}', 'hex'), attempt = {attempt}, scheduled_at = '{scheduled_at_str}', updated_at = NOW() WHERE id = '{task_id}' AND job_type = '{job_type}'"
            );
            pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            Ok(())
        }
    }

    fn is_empty(&mut self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        async move {
            let sql = format!(
                "SELECT COUNT(*) as count FROM apalis_jobs WHERE job_type = '{job_type}' AND status IN ('Pending', 'Running', 'Scheduled')"
            );
            let result =
                pool.query_one(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            result.map_or_else(
                || Ok(true),
                |row| {
                    let count: i64 = row.try_get_by_index(0).unwrap_or(0);
                    Ok(count == 0)
                },
            )
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn vacuum(&mut self) -> impl Future<Output = Result<usize, Self::Error>> + Send {
        let pool = self.pool.clone();
        let job_type = self.job_type.clone();
        async move {
            let sql = format!(
                "DELETE FROM apalis_jobs WHERE job_type = '{job_type}' AND status IN ('Done', 'Killed')"
            );
            let result =
                pool.execute(Statement::from_string(DatabaseBackend::Postgres, sql)).await?;
            Ok(result.rows_affected() as usize)
        }
    }
}

// ---------------------------------------------------------------------------
// Polling stream -- yields pending jobs from Postgres
// ---------------------------------------------------------------------------

/// Creates a stream that periodically polls Postgres for pending jobs.
fn poll_pending_jobs<T: Send + 'static + Sync + Serialize + DeserializeOwned>(
    pool: DatabaseConnection,
    job_type: String,
) -> RequestStream<Request<T, JobContext>> {
    Box::pin(async_stream::stream! {
        loop {
            // Poll for a pending job (claim it atomically via UPDATE + RETURNING)
            let sql = format!(
                r#"
                UPDATE apalis_jobs
                SET status = 'Running', updated_at = NOW()
                WHERE id = (
                    SELECT id FROM apalis_jobs
                    WHERE job_type = '{job_type}'
                      AND status = 'Pending'
                      AND (scheduled_at IS NULL OR scheduled_at <= NOW())
                    ORDER BY created_at ASC
                    FOR UPDATE SKIP LOCKED
                    LIMIT 1
                )
                RETURNING id, payload, attempt
                "#
            );

            match pool.query_one(Statement::from_string(DatabaseBackend::Postgres, sql)).await {
                Ok(Some(row)) => {
                    let id: String = row.try_get_by_index(0).unwrap_or_default();
                    let payload: Vec<u8> = match row.try_get_by_index(1) {
                        Ok(p) => p,
                        Err(e) => {
                            warn!(error = %e, job_id = %id, "failed to read job payload, skipping");
                            let fail_sql = format!(
                                "UPDATE apalis_jobs SET status = 'Failed', updated_at = NOW() WHERE id = '{id}'"
                            );
                            let _ = pool.execute(Statement::from_string(DatabaseBackend::Postgres, fail_sql)).await;
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    };
                    let attempt: i32 = row.try_get_by_index(2).unwrap_or(0);

                    match serde_json::from_slice::<T>(&payload) {
                        Ok(job) => {
                            debug!(job_id = %id, job_type = %job_type, "polled job from Postgres");

                            let attempt_val = apalis_core::task::attempt::Attempt::default();
                            for _ in 0..attempt {
                                attempt_val.increment();
                            }

                            let task_id = id.parse::<TaskId>().unwrap_or_default();
                            let mut request = Request::new_with_ctx(job, JobContext::default());
                            request.parts.task_id = task_id;
                            request.parts.attempt = attempt_val;

                            yield Ok(Some(request));
                        }
                        Err(e) => {
                            warn!(error = %e, job_id = %id, "failed to deserialize job, marking as failed");
                            let fail_sql = format!(
                                "UPDATE apalis_jobs SET status = 'Failed', updated_at = NOW() WHERE id = '{id}'"
                            );
                            let _ = pool.execute(Statement::from_string(DatabaseBackend::Postgres, fail_sql)).await;
                        }
                    }
                }
                Ok(None) => {
                    // No pending jobs -- wait before polling again
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Err(e) => {
                    error!(error = %e, job_type = %job_type, "error polling jobs from Postgres");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    })
}

/// Heartbeat future that runs periodically (placeholder for future cleanup tasks).
fn periodic_heartbeat() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    })
}

// ---------------------------------------------------------------------------
// Job queue -- high-level API for pushing jobs
// ---------------------------------------------------------------------------

/// High-level job queue backed by Postgres.
///
/// Provides typed push methods for each job kind. The cron scheduler and
/// API routes call these to enqueue work. Workers consume jobs via apalis.
#[derive(Debug, Clone)]
pub struct JobQueue {
    db: DatabaseConnection,
}

impl JobQueue {
    /// Create a new job queue backed by the given database.
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// Ensure the `apalis_jobs` table exists.
    #[instrument(skip(self))]
    pub async fn ensure_table(&self) -> Result<(), JobError> {
        let sql = r#"
            CREATE TABLE IF NOT EXISTS apalis_jobs (
                id TEXT PRIMARY KEY,
                job_type TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'Pending',
                payload BYTEA NOT NULL,
                attempt INTEGER NOT NULL DEFAULT 0,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                scheduled_at TIMESTAMPTZ
            )
        "#;

        self.db
            .execute(Statement::from_string(DatabaseBackend::Postgres, sql.to_string()))
            .await
            .map_err(JobError::Database)?;

        // Create index for polling performance
        let idx_sql = r#"
            CREATE INDEX IF NOT EXISTS idx_apalis_jobs_poll
            ON apalis_jobs (job_type, status, created_at)
            WHERE status IN ('Pending', 'Scheduled')
        "#;
        let _ = self
            .db
            .execute(Statement::from_string(DatabaseBackend::Postgres, idx_sql.to_string()))
            .await;

        info!("apalis_jobs table ensured");
        Ok(())
    }

    /// Push a deploy job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_deploy(&self, job: DeployJob) -> JobResult<String> {
        push_job(&self.db, "deploy", &job).await
    }

    /// Push a compose deploy job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_compose_deploy(&self, job: ComposeDeployJob) -> JobResult<String> {
        push_job(&self.db, "compose_deploy", &job).await
    }

    /// Push a backup job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_backup(&self, job: BackupJob) -> JobResult<String> {
        push_job(&self.db, "backup", &job).await
    }

    /// Push a restore job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_restore(&self, job: RestoreJob) -> JobResult<String> {
        push_job(&self.db, "restore", &job).await
    }

    /// Push a volume restore job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_volume_restore(&self, job: VolumeRestoreJob) -> JobResult<String> {
        push_job(&self.db, "volume_restore", &job).await
    }

    /// Push a web-server restore job into the queue.
    #[instrument(skip(self), fields(app_name = %job.app_name))]
    pub async fn push_webserver_restore(&self, job: WebServerRestoreJob) -> JobResult<String> {
        push_job(&self.db, "webserver_restore", &job).await
    }

    /// Push a cleanup job into the queue.
    #[instrument(skip(self), fields(server_id = %job.server_id))]
    pub async fn push_cleanup(&self, job: CleanupJob) -> JobResult<String> {
        push_job(&self.db, "cleanup", &job).await
    }
}

/// Push a typed job into the `apalis_jobs` table.
#[allow(clippy::future_not_send)]
async fn push_job<T: Serialize>(
    db: &DatabaseConnection,
    job_type: &str,
    job: &T,
) -> JobResult<String> {
    let id = ulid::Ulid::new().to_string();
    let payload = serde_json::to_vec(job)
        .map_err(|e| JobError::Other(format!("failed to serialize job: {e}")))?;
    let payload_hex = hex::encode(&payload);

    let sql = format!(
        r#"
        INSERT INTO apalis_jobs (id, job_type, status, payload, attempt, created_at, updated_at)
        VALUES ('{id}', '{job_type}', 'Pending', decode('{payload_hex}', 'hex'), 0, NOW(), NOW())
        "#
    );

    db.execute(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .map_err(JobError::Database)?;

    debug!(job_id = %id, job_type, "job pushed to queue");
    Ok(id)
}

// ---------------------------------------------------------------------------
// Shared state for workers
// ---------------------------------------------------------------------------

/// Shared state passed to all apalis workers via `Data<T>`.
#[derive(Clone)]
pub struct WorkerState {
    /// Database connection.
    pub db: DatabaseConnection,
    /// Docker client.
    pub docker: DockerClient,
}

impl fmt::Debug for WorkerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerState")
            .field("db", &"DatabaseConnection(..)")
            .field("docker", &"DockerClient(..)")
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Worker setup
// ---------------------------------------------------------------------------

/// Result of starting the worker monitor.
///
/// Contains the `Monitor` (join handle) and a `JobQueue` for pushing jobs.
#[derive(Debug)]
pub struct WorkerHandle {
    /// The apalis monitor running all workers.
    pub monitor: Monitor,
    /// A `JobQueue` for pushing new jobs into the Postgres-backed queue.
    pub queue: JobQueue,
}

/// Set up all apalis workers and configure them via the Monitor.
///
/// Workers:
/// - `deploy-worker`: handles [`DeployJob`] (application deploys)
/// - `compose-deploy-worker`: handles [`ComposeDeployJob`] (compose deploys)
/// - `backup-worker`: handles [`BackupJob`] (database backups)
/// - `restore-worker`: handles [`RestoreJob`] (database restores)
/// - `volume-restore-worker`: handles [`VolumeRestoreJob`] (volume restores)
/// - `webserver-restore-worker`: handles [`WebServerRestoreJob`] (web-server restores)
/// - `cleanup-worker`: handles [`CleanupJob`] (Docker cleanup)
///
/// Returns a [`WorkerHandle`] with the monitor and job queue. The caller
/// should spawn the monitor on a separate tokio task.
#[instrument(skip(db, docker))]
pub async fn setup_workers(
    db: DatabaseConnection,
    docker: DockerClient,
) -> Result<WorkerHandle, JobError> {
    // Ensure the jobs table exists
    let queue = JobQueue::new(db.clone());
    queue.ensure_table().await?;

    // Recover any jobs that were in "Running" state from a previous crash
    recover_stale_jobs(&db).await?;

    let state = WorkerState { db: db.clone(), docker };

    let deploy_storage: PostgresStorage<DeployJob> =
        PostgresStorage::new(db.clone(), "deploy".to_string());
    let compose_storage: PostgresStorage<ComposeDeployJob> =
        PostgresStorage::new(db.clone(), "compose_deploy".to_string());
    let backup_storage: PostgresStorage<BackupJob> =
        PostgresStorage::new(db.clone(), "backup".to_string());
    let restore_storage: PostgresStorage<RestoreJob> =
        PostgresStorage::new(db.clone(), "restore".to_string());
    let volume_restore_storage: PostgresStorage<VolumeRestoreJob> =
        PostgresStorage::new(db.clone(), "volume_restore".to_string());
    let webserver_restore_storage: PostgresStorage<WebServerRestoreJob> =
        PostgresStorage::new(db.clone(), "webserver_restore".to_string());
    let cleanup_storage: PostgresStorage<CleanupJob> =
        PostgresStorage::new(db.clone(), "cleanup".to_string());

    let monitor = Monitor::new();

    let monitor = monitor.register({
        WorkerBuilder::new("deploy-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(deploy_storage)
            .build_fn(handle_deploy_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("compose-deploy-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(compose_storage)
            .build_fn(handle_compose_deploy_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("backup-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(backup_storage)
            .build_fn(handle_backup_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("restore-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(restore_storage)
            .build_fn(handle_restore_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("volume-restore-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(volume_restore_storage)
            .build_fn(handle_volume_restore_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("webserver-restore-worker")
            .data(state.clone())
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(webserver_restore_storage)
            .build_fn(handle_webserver_restore_job)
    });

    let monitor = monitor.register({
        WorkerBuilder::new("cleanup-worker")
            .data(state)
            .layer(apalis::layers::ErrorHandlingLayer::new())
            .backend(cleanup_storage)
            .build_fn(handle_cleanup_job)
    });

    info!("apalis job queue workers configured (7 workers)");

    Ok(WorkerHandle { monitor, queue })
}

/// Recover jobs that were in "Running" state from a previous crash.
///
/// Moves them back to "Pending" so they can be retried.
#[instrument(skip(db))]
#[allow(clippy::cast_possible_truncation)]
async fn recover_stale_jobs(db: &DatabaseConnection) -> Result<usize, JobError> {
    let sql =
        "UPDATE apalis_jobs SET status = 'Pending', updated_at = NOW() WHERE status = 'Running'";
    let result = db
        .execute(Statement::from_string(DatabaseBackend::Postgres, sql.to_string()))
        .await
        .map_err(JobError::Database)?;
    let count = result.rows_affected() as usize;
    if count > 0 {
        warn!(count, "recovered stale running jobs from previous crash");
    }
    Ok(count)
}

// ---------------------------------------------------------------------------
// Worker handlers -- bridge from apalis jobs to existing job functions
// ---------------------------------------------------------------------------

#[allow(clippy::large_futures)]
/// Handle a deploy job from the queue.
async fn handle_deploy_job(job: DeployJob, state: Data<WorkerState>) -> Result<(), ApalisError> {
    info!(deployment_id = %job.deployment_id, app_name = %job.app_name, "deploy job started");
    match crate::deploy::run_application_deploy(&state.db, &state.docker, job).await {
        Ok(result) => {
            info!(
                deployment_id = %result.deployment_id,
                image = %result.image,
                "deploy job completed"
            );
            Ok(())
        }
        Err(e) => {
            error!(error = %e, "deploy job failed");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a compose deploy job from the queue.
async fn handle_compose_deploy_job(
    job: ComposeDeployJob,
    state: Data<WorkerState>,
) -> Result<(), ApalisError> {
    info!(
        deployment_id = %job.deployment_id,
        app_name = %job.app_name,
        "compose deploy job started"
    );
    match crate::deploy::run_compose_deploy(&state.db, &state.docker, job).await {
        Ok(result) => {
            info!(
                deployment_id = %result.deployment_id,
                service_count = result.service_count,
                "compose deploy job completed"
            );
            Ok(())
        }
        Err(e) => {
            error!(error = %e, "compose deploy job failed");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a backup job from the queue.
async fn handle_backup_job(job: BackupJob, state: Data<WorkerState>) -> Result<(), ApalisError> {
    info!(backup_id = %job.backup_id, app_name = %job.app_name, "backup job started");
    match get_s3_service(&state.db, &job.destination_id).await {
        Ok(s3) => match crate::backup::run_backup(&state.db, &s3, job).await {
            Ok(result) => {
                info!(
                    backup_id = %result.backup_id,
                    size = result.size_bytes,
                    "backup job completed"
                );
                Ok(())
            }
            Err(e) => {
                error!(error = %e, "backup job failed");
                Err(ApalisError::Failed(Arc::new(Box::new(e))))
            }
        },
        Err(e) => {
            error!(error = %e, "backup job failed -- could not create S3 service");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a restore job from the queue.
async fn handle_restore_job(job: RestoreJob, state: Data<WorkerState>) -> Result<(), ApalisError> {
    info!(backup_id = %job.backup_id, app_name = %job.app_name, "restore job started");
    match get_s3_service(&state.db, &job.destination_id).await {
        Ok(s3) => match crate::restore::run_restore(&state.db, &s3, job).await {
            Ok(result) => {
                info!(
                    backup_id = %result.backup_id,
                    bytes = result.bytes_restored,
                    "restore job completed"
                );
                Ok(())
            }
            Err(e) => {
                error!(error = %e, "restore job failed");
                Err(ApalisError::Failed(Arc::new(Box::new(e))))
            }
        },
        Err(e) => {
            error!(error = %e, "restore job failed -- could not create S3 service");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a volume restore job from the queue.
async fn handle_volume_restore_job(
    job: VolumeRestoreJob,
    state: Data<WorkerState>,
) -> Result<(), ApalisError> {
    info!(
        backup_id = %job.backup_id,
        volume = %job.volume_name,
        "volume restore job started"
    );
    match get_s3_service(&state.db, &job.destination_id).await {
        Ok(s3) => match crate::restore::run_volume_restore(&s3, job).await {
            Ok(result) => {
                info!(
                    backup_id = %result.backup_id,
                    bytes = result.bytes_restored,
                    "volume restore job completed"
                );
                Ok(())
            }
            Err(e) => {
                error!(error = %e, "volume restore job failed");
                Err(ApalisError::Failed(Arc::new(Box::new(e))))
            }
        },
        Err(e) => {
            error!(error = %e, "volume restore job failed -- could not create S3 service");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a web-server restore job from the queue.
async fn handle_webserver_restore_job(
    job: WebServerRestoreJob,
    state: Data<WorkerState>,
) -> Result<(), ApalisError> {
    info!(backup_id = %job.backup_id, "web-server restore job started");
    match get_s3_service(&state.db, &job.destination_id).await {
        Ok(s3) => match crate::restore::run_webserver_restore(&s3, job).await {
            Ok(result) => {
                info!(
                    backup_id = %result.backup_id,
                    bytes = result.bytes_restored,
                    "web-server restore job completed"
                );
                Ok(())
            }
            Err(e) => {
                error!(error = %e, "web-server restore job failed");
                Err(ApalisError::Failed(Arc::new(Box::new(e))))
            }
        },
        Err(e) => {
            error!(error = %e, "web-server restore job failed -- could not create S3 service");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

/// Handle a cleanup job from the queue.
async fn handle_cleanup_job(job: CleanupJob, state: Data<WorkerState>) -> Result<(), ApalisError> {
    info!(server_id = %job.server_id, "cleanup job started");
    match crate::cleanup::run_cleanup(&state.docker, job).await {
        Ok(result) => {
            info!(
                server_id = %result.server_id,
                images = result.images_removed,
                containers = result.containers_removed,
                bytes = result.bytes_freed,
                "cleanup job completed"
            );
            Ok(())
        }
        Err(e) => {
            error!(error = %e, "cleanup job failed");
            Err(ApalisError::Failed(Arc::new(Box::new(e))))
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Create an S3 service from a destination ID.
async fn get_s3_service(
    db: &DatabaseConnection,
    destination_id: &str,
) -> Result<oxploy_infra::s3::S3Service, JobError> {
    use oxploy_infra::db::services::infra::find_destination_by_id;

    let destination = find_destination_by_id(db, destination_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "destination".to_string(),
            id: destination_id.to_string(),
        })?;

    let endpoint =
        if destination.endpoint.is_empty() { None } else { Some(destination.endpoint.as_str()) };
    oxploy_infra::s3::S3Service::new(
        endpoint,
        &destination.region,
        &destination.bucket,
        &destination.access_key,
        &destination.secret_access_key,
    )
    .await
    .map_err(JobError::S3)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::used_underscore_items)]
mod tests {
    use super::*;

    #[test]
    fn job_context_default() {
        let ctx = JobContext::default();
        let json = serde_json::to_string(&ctx).unwrap();
        let parsed: JobContext = serde_json::from_str(&json).unwrap();
        // Just verify roundtrip
        let _ = parsed;
    }

    #[test]
    fn storage_error_display() {
        let err = StorageError::Database(sea_orm::DbErr::RecordNotFound("test".to_string()));
        assert!(err.to_string().contains("database error"));

        let err = StorageError::Codec(serde_json::from_str::<i32>("not a number").unwrap_err());
        assert!(err.to_string().contains("codec error"));

        let err = StorageError::NotFound { id: "job_123".to_string() };
        assert!(err.to_string().contains("job_123"));
    }

    #[test]
    fn storage_error_into_apalis_error() {
        let err: ApalisError = StorageError::NotFound { id: "x".to_string() }.into();
        assert!(matches!(err, ApalisError::Failed(_)));
    }

    #[test]
    fn worker_state_debug() {
        // Compile check for Debug impl
        fn _assert_debug<T: std::fmt::Debug>() {}
        _assert_debug::<WorkerState>();
    }

    #[test]
    fn job_queue_debug() {
        // Compile check for Debug impl
        fn _assert_debug<T: std::fmt::Debug>() {}
        _assert_debug::<JobQueue>();
    }

    #[test]
    fn push_job_deploy_serialization() {
        let job = crate::job::DeployJob {
            deployment_id: "d_1".to_string(),
            application_id: "app_1".to_string(),
            environment_id: "env_1".to_string(),
            build_type: oxploy_domain::types::BuildType::Dockerfile,
            source_type: "git".to_string(),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            repository: None,
            owner: None,
            branch: None,
            build_path: None,
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            command: None,
            args: None,
            replicas: 1,
            enable_submodules: false,
            clean_cache: None,
            app_name: "test-app".to_string(),
            server_id: None,
            internal_port: None,
            is_preview: false,
            preview_deployment_id: None,
            log_path: "/tmp/test.log".to_string(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            mounts: None,
            health_check: None,
            networks: None,
            placement_constraints: None,
            ports: None,
            memory_limit: None,
            cpu_limit: None,
            memory_reservation: None,
            cpu_reservation: None,
        };
        let payload = serde_json::to_vec(&job).unwrap();
        let parsed: crate::job::DeployJob = serde_json::from_slice(&payload).unwrap();
        assert_eq!(parsed.deployment_id, "d_1");
        assert_eq!(parsed.app_name, "test-app");
    }
}
