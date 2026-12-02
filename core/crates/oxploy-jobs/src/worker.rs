//! Queue worker pool and job dispatcher (P02.S03).
//!
//! Claims rows from the durable `job` table via [`crate::queue::Worker`] and
//! dispatches every [`JobKind`] to its executor. Credentials are resolved from
//! the database at execution time rather than stored in `job.payload`.

use std::sync::Arc;
use std::time::Duration;

use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_libsql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_mysql_by_id, find_postgres_by_id, find_redis_by_id,
};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::s3::S3Service;
use sea_orm::DatabaseConnection;
use tracing::{error, info, warn};

use crate::cancel::CancelScope;
use crate::job::{
    BackupJob, CleanupJob, ComposeDeployJob, DatabaseDeployJob, DatabaseRestoreType, DeployJob,
    RestoreJob, VolumeRestoreJob, WebServerRestoreJob,
};
use crate::queue::{JobHandler, Worker};
use crate::{JobError, JobResult, backup, cleanup, db_deploy, deploy, restore, secrets};

/// Default polling interval when the queue has no claimable jobs.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Default number of concurrent queue workers started by `oxploy serve`.
pub const DEFAULT_WORKER_COUNT: usize = 4;

/// Dispatches claimed [`job::Model`] rows to their concrete executors.
#[derive(Clone)]
pub struct QueueDispatcher {
    docker: DockerClient,
}

impl std::fmt::Debug for QueueDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueDispatcher").finish_non_exhaustive()
    }
}

impl QueueDispatcher {
    /// Create a dispatcher backed by `docker`.
    #[must_use]
    pub const fn new(docker: DockerClient) -> Self {
        Self { docker }
    }
}

impl JobHandler for QueueDispatcher {
    /// The job, run on its own. Nothing asks it to stop, so its deploy is
    /// never given up.
    async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<()> {
        Box::pin(self.run_job(db, job, &CancelScope::new())).await
    }

    /// The job, run with the [`CancelScope`] its worker stops when the job is
    /// asked to stop. A deploy given up ends with [`JobError::Cancelled`].
    async fn run_with_cancel<'a>(
        &'a self,
        db: &'a DatabaseConnection,
        job: &'a job::Model,
        cancel: &'a CancelScope,
    ) -> JobResult<()> {
        Box::pin(self.run_job(db, job, cancel)).await
    }
}

impl QueueDispatcher {
    async fn run_job(
        &self,
        db: &DatabaseConnection,
        job: &job::Model,
        cancel: &CancelScope,
    ) -> JobResult<()> {
        match job.kind {
            JobKind::Deploy => {
                let mut payload: DeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid deploy payload: {e}")))?;
                // Rehydrate build_secrets from the application row if omitted from the payload.
                if payload.build_secrets.is_none()
                    && let Ok(Some(app)) = oxploy_infra::db::services::core::find_application_by_id(
                        db,
                        &payload.application_id,
                    )
                    .await
                {
                    payload.build_secrets = app.build_secrets;
                }
                if payload.is_preview {
                    Box::pin(deploy::run_preview_deploy(db, &self.docker, payload, cancel)).await?;
                } else {
                    Box::pin(deploy::run_application_deploy(db, &self.docker, payload, cancel))
                        .await?;
                }
                Ok(())
            }
            JobKind::ComposeDeploy => {
                let payload: ComposeDeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid compose_deploy payload: {e}")))?;
                deploy::run_compose_deploy(db, &self.docker, payload, cancel).await?;
                Ok(())
            }
            JobKind::DatabaseDeploy => {
                let payload: DatabaseDeployJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid database_deploy payload: {e}"))
                    })?;
                db_deploy::run_database_deploy(db, &self.docker, payload).await
            }
            JobKind::Backup => {
                let mut payload: BackupJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid backup payload: {e}")))?;
                let s3 = build_s3_for_destination(db, &payload.destination_id).await?;
                if payload.database_password.is_none() {
                    payload.database_password =
                        resolve_backup_db_password(db, &payload.backup_id).await?;
                }
                backup::run_backup(db, &s3, payload).await?;
                Ok(())
            }
            JobKind::Restore => {
                let mut payload: RestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid restore payload: {e}")))?;
                let s3 = build_s3_for_destination(db, &payload.destination_id).await?;
                if payload.database_password.is_empty() {
                    payload.database_password =
                        resolve_restore_db_password(db, &payload.backup_id, &payload.database_type)
                            .await?
                            .unwrap_or_default();
                }
                restore::run_restore(db, &s3, payload).await?;
                Ok(())
            }
            JobKind::VolumeRestore => {
                let payload: VolumeRestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid volume_restore payload: {e}")))?;
                let s3 = build_s3_for_destination(db, &payload.destination_id).await?;
                restore::run_volume_restore(&s3, payload).await?;
                Ok(())
            }
            JobKind::WebServerRestore => {
                let payload: WebServerRestoreJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        JobError::Other(format!("invalid web_server_restore payload: {e}"))
                    })?;
                let s3 = build_s3_for_destination(db, &payload.destination_id).await?;
                restore::run_webserver_restore(&s3, payload).await?;
                Ok(())
            }
            JobKind::Cleanup => {
                let payload: CleanupJob = serde_json::from_value(job.payload.clone())
                    .map_err(|e| JobError::Other(format!("invalid cleanup payload: {e}")))?;
                cleanup::run_cleanup(db, &self.docker, payload).await?;
                Ok(())
            }
        }
    }
}

async fn build_s3_for_destination(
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
    let endpoint = if dest.endpoint.is_empty() { None } else { Some(dest.endpoint.as_str()) };
    S3Service::new(endpoint, &dest.region, &dest.bucket, &access_key, &secret_key)
        .await
        .map_err(JobError::S3)
}

async fn resolve_backup_db_password(
    db: &DatabaseConnection,
    backup_id: &str,
) -> JobResult<Option<String>> {
    let Some(record) = find_backup_by_id(db, backup_id).await? else {
        return Ok(None);
    };
    if let Some(id) = record.postgres_id.as_deref()
        && let Some(pg) = find_postgres_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&pg.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    if let Some(id) = record.mysql_id.as_deref()
        && let Some(m) = find_mysql_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&m.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    if let Some(id) = record.mariadb_id.as_deref()
        && let Some(m) = find_mariadb_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&m.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    if let Some(id) = record.mongo_id.as_deref()
        && let Some(m) = find_mongo_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&m.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    if let Some(id) = record.libsql_id.as_deref()
        && let Some(l) = find_libsql_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&l.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    Ok(None)
}

async fn resolve_restore_db_password(
    db: &DatabaseConnection,
    backup_id: &str,
    db_type: &DatabaseRestoreType,
) -> JobResult<Option<String>> {
    if let Some(pw) = resolve_backup_db_password(db, backup_id).await? {
        return Ok(Some(pw));
    }
    if matches!(db_type, DatabaseRestoreType::Redis)
        && let Some(record) = find_backup_by_id(db, backup_id).await?
        && let Some(id) = record.postgres_id.as_deref()
        && let Some(r) = find_redis_by_id(db, id).await?
    {
        return secrets::decrypt_stored(&r.database_password)
            .map(Some)
            .map_err(|e| JobError::Other(e.to_string()));
    }
    Ok(None)
}

/// Spawn `worker_count` background queue workers that poll for and execute
/// queued jobs until the process exits.
pub fn spawn_worker_pool(
    db: &DatabaseConnection,
    docker: DockerClient,
    worker_count: usize,
) -> Vec<tokio::task::JoinHandle<()>> {
    let count = worker_count.max(1);
    let dispatcher = Arc::new(QueueDispatcher::new(docker));
    let pid = std::process::id();
    let mut handles = Vec::with_capacity(count);
    for idx in 0..count {
        let worker_id = format!("worker-{pid}-{idx}");
        let worker = Worker::new(db.clone(), worker_id.clone());
        let job_runner = Arc::clone(&dispatcher);
        handles.push(tokio::spawn(async move {
            info!(worker_id = %worker_id, "queue worker started");
            loop {
                match Box::pin(worker.run_next(job_runner.as_ref())).await {
                    Ok(Some(finished)) => {
                        info!(
                            worker_id = %worker_id,
                            job_id = %finished.id,
                            kind = %finished.kind,
                            status = %finished.status,
                            "queue job finished"
                        );
                    }
                    Ok(None) => {
                        tokio::time::sleep(IDLE_POLL_INTERVAL).await;
                    }
                    Err(e) => {
                        error!(worker_id = %worker_id, error = %e, "queue worker error");
                        tokio::time::sleep(IDLE_POLL_INTERVAL).await;
                    }
                }
            }
        }));
    }
    warn!(worker_count = count, "queue worker pool spawned");
    handles
}
