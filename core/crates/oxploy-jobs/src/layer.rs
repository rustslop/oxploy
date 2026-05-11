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
        format!(
            "SELECT pg_try_advisory_xact_lock(hashtext('{server_id}')) AS acquired"
        ),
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
        Some(server_id) if !server_id.is_empty() => {
            try_acquire_deploy_lock(db, server_id).await
        }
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
        Some(server_id) if !server_id.is_empty() => {
            try_acquire_deploy_lock(db, server_id).await
        }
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
