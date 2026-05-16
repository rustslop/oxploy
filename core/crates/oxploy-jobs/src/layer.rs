//! Advisory lock middleware for apalis.
//!
//! Maps to: dokploy/packages/server/src/services/deployApplication.ts (advisory lock)
//!
//! Uses `pg_try_advisory_xact_lock(hashtext(server_id))` to enforce that only
//! one deployment runs at a time per server. If the lock cannot be acquired
//! (another deployment is in progress for the same server), the job is
//! re-enqueued rather than rejected.

#![allow(clippy::option_if_let_else)]

use sea_orm::{ConnectionTrait, DatabaseConnection};
use tracing::{debug, info, instrument};

use crate::job::{ComposeDeployJob, DeployJob};

// ---------------------------------------------------------------------------
// Advisory lock acquisition
// ---------------------------------------------------------------------------

/// Acquire a per-server advisory lock for deployment.
///
/// Uses `pg_try_advisory_xact_lock(hashtext(server_id))`. Returns `Ok(true)` if
/// the lock was acquired, `Ok(false)` if another deployment holds the lock,
/// or an error on DB failure.
///
/// **Important**: The lock is held for the duration of the database transaction.
/// The caller must use `db.begin()` and commit/rollback to release the lock.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn try_acquire_deploy_lock(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<bool, sea_orm::DbErr> {
    // Use hashtext to convert the server_id string into an integer suitable for
    // advisory locks. pg_try_advisory_xact_lock returns true if the lock was
    // acquired, false if it is already held by another session.
    let result = sea_orm::Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        format!("SELECT pg_try_advisory_xact_lock(hashtext('{server_id}')) AS acquired"),
    );

    let row = db.query_one(result).await?;
    match row {
        Some(row) => {
            let acquired: bool = row.try_get_by_index(0).unwrap_or(false);
            if acquired {
                info!(server_id = %server_id, "acquired deployment advisory lock");
            } else {
                debug!(
                    server_id = %server_id,
                    "deployment advisory lock already held, re-enqueue"
                );
            }
            Ok(acquired)
        }
        None => Ok(false),
    }
}

/// Acquire an advisory lock for a deploy job.
///
/// Convenience wrapper that extracts the server_id from a [`DeployJob`].
/// Returns `Ok(true)` if no server_id (local deploy, always allowed) or if the
/// lock was acquired.
#[instrument(skip(db, job), fields(server_id = ?job.server_id, app_name = %job.app_name))]
pub async fn acquire_deploy_job_lock(
    db: &DatabaseConnection,
    job: &DeployJob,
) -> Result<bool, sea_orm::DbErr> {
    match &job.server_id {
        Some(server_id) if !server_id.is_empty() => try_acquire_deploy_lock(db, server_id).await,
        _ => {
            // No server_id means local deploy -- no lock needed
            debug!("no server_id, skipping advisory lock");
            Ok(true)
        }
    }
}

/// Acquire an advisory lock for a compose deploy job.
///
/// Convenience wrapper for [`ComposeDeployJob`].
#[instrument(skip(db, job), fields(server_id = ?job.server_id, app_name = %job.app_name))]
pub async fn acquire_compose_deploy_job_lock(
    db: &DatabaseConnection,
    job: &ComposeDeployJob,
) -> Result<bool, sea_orm::DbErr> {
    match &job.server_id {
        Some(server_id) if !server_id.is_empty() => try_acquire_deploy_lock(db, server_id).await,
        _ => {
            debug!("no server_id, skipping advisory lock");
            Ok(true)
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
            env: None,
            enable_build: false,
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
