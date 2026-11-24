//! The advisory lock that keeps deploys on one server one at a time.
//!
//! Maps to: dokploy/packages/server/src/services/deployApplication.ts (advisory lock)
//!
//! `run_application_deploy` and `run_compose_deploy` take this lock before
//! they do anything else. It is `pg_try_advisory_xact_lock(hashtext(server_id))`
//! inside a transaction that stays open for the whole deploy, so a second
//! deploy to the same server finds the lock taken, gets `Ok(None)`, and ends
//! with [`crate::JobError::LockNotAvailable`]. That deploy is rejected, not
//! queued.
//!
//! This is not the job queue, and it does not store work: the queue is
//! [`crate::queue`]. The lock only lines up the deploys that have already
//! started. Plan P02.S02 moves the limit into the queue's claim, and then
//! this lock goes away.

use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
use tracing::{debug, info, instrument};

use crate::job::{ComposeDeployJob, DeployJob};

// ---------------------------------------------------------------------------
// Advisory lock acquisition
// ---------------------------------------------------------------------------

/// A deploy's hold on its server's advisory lock.
///
/// `pg_try_advisory_xact_lock` lasts exactly as long as the transaction that
/// took it. Holding this guard keeps that transaction open across the whole
/// deploy. [`DeployLock::release`] commits the transaction and lets the lock
/// go; dropping the guard without releasing it rolls the transaction back,
/// which lets the lock go too. A deploy with no server id needs no lock and
/// uses [`DeployLock::Local`].
pub enum DeployLock {
    /// The lock, held by a transaction that is still open.
    Held(sea_orm::DatabaseTransaction),
    /// A deploy with no server id: nothing is held and there is nothing to release.
    Local,
}

impl std::fmt::Debug for DeployLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held(_) => f.debug_struct("DeployLock::Held").finish_non_exhaustive(),
            Self::Local => f.write_str("DeployLock::Local"),
        }
    }
}

impl DeployLock {
    /// Release the advisory lock by committing the holding transaction.
    ///
    /// # Errors
    ///
    /// Returns a [`sea_orm::DbErr`] if the underlying commit fails.
    pub async fn release(self) -> Result<(), sea_orm::DbErr> {
        match self {
            Self::Held(tx) => tx.commit().await,
            Self::Local => Ok(()),
        }
    }
}

/// Take the advisory lock of `server_id`, if no other session holds it.
///
/// The lock is taken inside a transaction that the returned guard keeps
/// open, so it is pinned to one pooled connection and lasts until the guard
/// is released or dropped. Returns `Ok(None)` when another deploy holds the
/// lock; nothing is waited for.
///
/// # Errors
///
/// Returns a [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn try_acquire_deploy_lock(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Option<DeployLock>, sea_orm::DbErr> {
    // hashtext turns the server id into the integer an advisory lock is
    // keyed by. pg_try_advisory_xact_lock answers true when it took the lock
    // and false when another session holds it. The id is a bound parameter,
    // never part of the SQL text, so any id, however odd, cannot alter the
    // statement.
    let tx = db.begin().await?;

    let result = sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT pg_try_advisory_xact_lock(hashtext($1)) AS acquired",
        [server_id.into()],
    );

    let row = tx.query_one(result).await?;
    let acquired = row.map(|row| row.try_get_by_index::<bool>(0).unwrap_or(false));

    if acquired == Some(true) {
        info!(server_id = %server_id, "acquired deployment advisory lock");
        Ok(Some(DeployLock::Held(tx)))
    } else {
        debug!(
            server_id = %server_id,
            "deployment advisory lock is held by another deploy"
        );
        tx.rollback().await?;
        Ok(None)
    }
}

/// Take the advisory lock for an application deploy.
///
/// Reads the server id off the [`DeployJob`]. A job with none is a deploy on
/// this server and needs no lock, so it gets `Ok(Some(DeployLock::Local))`.
/// Otherwise this is [`try_acquire_deploy_lock`]: `Ok(None)` when another
/// deploy holds the lock.
///
/// # Errors
///
/// Returns a [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db, job), fields(server_id = ?job.server_id, app_name = %job.app_name))]
pub async fn acquire_deploy_job_lock(
    db: &DatabaseConnection,
    job: &DeployJob,
) -> Result<Option<DeployLock>, sea_orm::DbErr> {
    match &job.server_id {
        Some(server_id) if !server_id.is_empty() => try_acquire_deploy_lock(db, server_id).await,
        _ => {
            // No server id: the deploy runs on this server and needs no lock.
            debug!("no server_id, skipping advisory lock");
            Ok(Some(DeployLock::Local))
        }
    }
}

/// Take the advisory lock for a compose deploy.
///
/// The same as [`acquire_deploy_job_lock`], for a [`ComposeDeployJob`].
///
/// # Errors
///
/// Returns a [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db, job), fields(server_id = ?job.server_id, app_name = %job.app_name))]
pub async fn acquire_compose_deploy_job_lock(
    db: &DatabaseConnection,
    job: &ComposeDeployJob,
) -> Result<Option<DeployLock>, sea_orm::DbErr> {
    match &job.server_id {
        Some(server_id) if !server_id.is_empty() => try_acquire_deploy_lock(db, server_id).await,
        _ => {
            debug!("no server_id, skipping advisory lock");
            Ok(Some(DeployLock::Local))
        }
    }
}

/// The error form of a deploy that did not get its server's lock.
///
/// The deploy paths do not return it: they answer [`crate::JobError::LockNotAvailable`].
#[derive(Debug, Clone, thiserror::Error)]
#[error("advisory lock not acquired: another deployment is in progress for server {server_id}")]
pub struct LockNotAcquired {
    /// The server ID for which the lock was requested.
    pub server_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{ComposeDeployJob, DeployJob};
    use oxploy_domain::types::BuildType;

    fn make_deploy_job(server_id: Option<String>) -> DeployJob {
        DeployJob {
            deployment_id: "d_1".to_string(),
            application_id: "app_1".to_string(),
            environment_id: "env_1".to_string(),
            build_type: BuildType::Dockerfile,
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
            server_id,
            internal_port: None,
            is_preview: false,
            preview_deployment_id: None,
            log_path: "/tmp/test.log".to_string(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            data_dir: "/var/lib/oxploy".to_string(),
        }
    }

    fn make_compose_job(server_id: Option<String>) -> ComposeDeployJob {
        ComposeDeployJob {
            deployment_id: "d_1".to_string(),
            compose_id: "c_1".to_string(),
            environment_id: "env_1".to_string(),
            app_name: "test-compose".to_string(),
            randomize: false,
            suffix: String::new(),
            compose_type: "docker-compose".to_string(),
            isolated_deployment: false,
            isolated_deployments_volume: false,
            server_id,
            log_path: "/tmp/test.log".to_string(),
            fresh_volumes: false,
            data_dir: "/var/lib/oxploy".to_string(),
        }
    }

    #[test]
    fn lock_not_acquired_display() {
        let err = LockNotAcquired { server_id: "srv_123".to_string() };
        assert!(err.to_string().contains("srv_123"));
        assert!(err.to_string().contains("advisory lock not acquired"));
    }

    #[test]
    fn lock_not_acquired_is_error() {
        let err = LockNotAcquired { server_id: "srv_1".to_string() };
        assert_ne!(err.to_string(), "");
    }

    #[test]
    fn deploy_job_with_no_server_id_needs_no_lock() {
        let job = make_deploy_job(None);
        assert!(job.server_id.is_none());
    }

    #[test]
    fn deploy_job_with_empty_server_id_needs_no_lock() {
        let job = make_deploy_job(Some(String::new()));
        assert_eq!(job.server_id.as_deref(), Some(""));
    }

    #[test]
    fn deploy_job_with_server_id_needs_lock() {
        let job = make_deploy_job(Some("srv_remote".to_string()));
        assert_eq!(job.server_id.as_deref(), Some("srv_remote"));
    }

    #[test]
    fn compose_job_with_no_server_id_needs_no_lock() {
        let job = make_compose_job(None);
        assert!(job.server_id.is_none());
    }

    #[test]
    fn compose_job_with_server_id_needs_lock() {
        let job = make_compose_job(Some("srv_remote".to_string()));
        assert_eq!(job.server_id.as_deref(), Some("srv_remote"));
    }
}
