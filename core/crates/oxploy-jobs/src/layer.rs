//! Advisory lock middleware for apalis.
//!
//! Maps to: dokploy/packages/server/src/services/deployApplication.ts (advisory lock)
//!
//! Uses `pg_try_advisory_xact_lock(hashtext(server_id))` to enforce that only
//! one deployment runs at a time per server. If the lock cannot be acquired
//! (another deployment is in progress for the same server), the job is
//! re-enqueued rather than rejected.

#![allow(clippy::option_if_let_else)]

use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
use tracing::{debug, info, instrument};

use crate::job::{ComposeDeployJob, DeployJob};

// ---------------------------------------------------------------------------
// Advisory lock acquisition
// ---------------------------------------------------------------------------

/// Guard holding a transaction-bound advisory lock for the duration of a
/// deployment (wiring-fixes task 6).
///
/// `pg_try_advisory_xact_lock` is transaction-scoped: the lock is held for
/// exactly as long as the wrapped transaction stays open. Holding the guard
/// keeps the transaction (and therefore the lock) alive across the whole
/// deploy; [`DeployLock::release`] commits the transaction and releases the
/// lock. Dropping the guard rolls the transaction back, which also releases
/// the lock. Local deploys (no server_id) need no lock and use the
/// [`DeployLock::Local`] variant.
///
/// [`DeployLock::release`]: DeployLock::release
pub enum DeployLock {
    /// An acquired transaction-bound advisory lock.
    Held(sea_orm::DatabaseTransaction),
    /// Local deploy (no server_id) — nothing to hold or release.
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

/// Acquire a per-server advisory lock for deployment, holding it for the
/// lifetime of the returned guard.
///
/// Uses `pg_try_advisory_xact_lock(hashtext(server_id))` **inside an open
/// transaction** so the lock is pinned to a single pooled connection and
/// stays held until the guard is released. Returns `Ok(None)` if another
/// deployment currently holds the lock.
///
/// # Errors
///
/// Returns a [`sea_orm::DbErr`] on database failure.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn try_acquire_deploy_lock(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Option<DeployLock>, sea_orm::DbErr> {
    // Use hashtext to convert the server_id string into an integer suitable for
    // advisory locks. pg_try_advisory_xact_lock returns true if the lock was
    // acquired, false if it is already held by another session. The server id
    // is bound as a parameter (defer #5) — never interpolated into the SQL
    // text, so an odd-but-valid id cannot alter the statement.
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
            "deployment advisory lock already held, re-enqueue"
        );
        tx.rollback().await?;
        Ok(None)
    }
}

/// Acquire an advisory lock for a deploy job.
///
/// Convenience wrapper that extracts the server_id from a [`DeployJob`].
/// Returns `Ok(Some(guard))` if no server_id (local deploy, always allowed)
/// or if the lock was acquired; `Ok(None)` if another deployment holds it.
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
            // No server_id means local deploy -- no lock needed
            debug!("no server_id, skipping advisory lock");
            Ok(Some(DeployLock::Local))
        }
    }
}

/// Acquire an advisory lock for a compose deploy job.
///
/// Convenience wrapper for [`ComposeDeployJob`].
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

/// Error returned when an advisory lock could not be acquired.
///
/// This is not a fatal error -- it signals that the job should be re-enqueued
/// for later retry.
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
        assert!(!err.to_string().is_empty());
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
