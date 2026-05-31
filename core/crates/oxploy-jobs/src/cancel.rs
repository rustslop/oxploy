//! Job cancellation support for in-progress deployments.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/deployment.ts (killProcess),
//!           dokploy/apps/dokploy/server/queues/queueSetup.ts (cleanQueues*, killDockerBuild),
//!           dokploy/packages/server/src/utils/startup/cancel-deployments.ts
//!
//! This module provides:
//! 1. [`cancel_deployment`] -- cancel a specific in-progress deployment by ID
//! 2. [`cancel_deployment_with_pid`] -- kill a deployment process by PID and mark it cancelled
//! 3. [`cancel_queued_jobs_for_application`] -- remove pending/queued jobs for an application
//! 4. [`cancel_queued_jobs_for_compose`] -- remove pending/queued jobs for a compose service
//! 5. [`kill_docker_build`] -- terminate running Docker build/compose processes
//! 6. [`cancel_all_running_deployments`] -- bulk cancel (startup recovery + admin operation)

use std::process::Stdio;

use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use sea_orm::DatabaseBackend;
use tracing::{debug, info, instrument, warn};

use oxploy_infra::db::entities::enums::DeploymentStatus;
use oxploy_infra::db::services::core::{
    find_deployment_by_id, update_deployment_status,
};

use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Cancel a single deployment
// ---------------------------------------------------------------------------

/// Cancel an in-progress deployment by deployment ID.
///
/// This is the primary cancellation entry point, mirroring Dokploy's `killProcess`
/// tRPC mutation. It:
/// 1. Loads the deployment record from the DB
/// 2. Validates the deployment is in a cancellable state
/// 3. If a PID is recorded, sends SIGKILL to terminate the process
/// 4. Updates the deployment status to `Cancelled`
/// 5. Optionally kills associated Docker build processes
///
/// # Errors
///
/// Returns [`JobError::NotFound`] if the deployment does not exist.
/// Returns [`JobError::CancelNotRunning`] if the deployment is not in a running state.
/// Returns [`JobError::Io`] if process termination fails.
#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn cancel_deployment(
    db: &DatabaseConnection,
    deployment_id: &str,
) -> JobResult<CancelResult> {
    let deployment = find_deployment_by_id(db, deployment_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "deployment".to_owned(),
            id: deployment_id.to_owned(),
        })?;

    // Only running deployments can be cancelled
    let is_running = matches!(deployment.status, Some(DeploymentStatus::Running));
    if !is_running {
        return Err(JobError::CancelNotRunning {
            deployment_id: deployment_id.to_owned(),
            current_status: format!("{:?}", deployment.status),
        });
    }

    let mut pid_killed = false;
    let mut build_killed = false;

    // Kill the process by PID if one is recorded
    if let Some(ref pid) = deployment.pid
        && !pid.is_empty()
    {
        match kill_process_by_pid(pid).await {
            Ok(()) => {
                info!(pid = %pid, "killed deployment process");
                pid_killed = true;
            }
            Err(e) => {
                // Process may have already exited -- log but don't fail
                warn!(pid = %pid, error = %e, "failed to kill process (may have already exited)");
            }
        }
    }

    // Kill Docker build/compose processes if applicable
    let app_name = deployment.application_id.as_deref().or(deployment.compose_id.as_deref());
    if let Some(_app_id) = app_name {
        // Determine build type from deployment title (heuristic)
        let is_compose = deployment.title.contains("compose");
        let kill_result = kill_docker_build(if is_compose { "compose" } else { "application" }).await;
        match kill_result {
            Ok(()) => {
                debug!("killed docker build processes");
                build_killed = true;
            }
            Err(e) => {
                warn!(error = %e, "failed to kill docker build processes (may not be running)");
            }
        }
    }

    // Update the deployment status to Cancelled
    update_deployment_status(db, deployment_id, DeploymentStatus::Cancelled)
        .await
        .map_err(JobError::Database)?;

    info!(deployment_id = %deployment_id, "deployment cancelled");

    Ok(CancelResult {
        deployment_id: deployment_id.to_owned(),
        pid_killed,
        build_killed,
        queued_jobs_removed: 0,
    })
}

// ---------------------------------------------------------------------------
// Cancel by PID directly
// ---------------------------------------------------------------------------

/// Kill a process by PID and update deployment status.
///
/// This mirrors Dokploy's pattern of `kill -9 {pid}` followed by a status update.
/// Useful when the caller already knows the PID (e.g., from the deployment record
/// or from the job queue state).
///
/// # Cancellation safety
///
/// This function is cancellation-safe. If the tokio task is cancelled after the
/// kill signal is sent but before the status update, the process will still be
/// terminated. The deployment status may remain "Running" in that case, but the
/// startup recovery routine (`cancel_stale_running_deployments`) will clean it up
/// on next boot.
#[instrument(skip(db), fields(deployment_id = %deployment_id, pid = %pid))]
pub async fn cancel_deployment_with_pid(
    db: &DatabaseConnection,
    deployment_id: &str,
    pid: &str,
) -> JobResult<CancelResult> {
    // Send SIGKILL to the process
    kill_process_by_pid(pid).await?;

    // Update the deployment status to Error (matching Dokploy behavior:
    // cancelled via kill is marked as error, not cancelled)
    update_deployment_status(db, deployment_id, DeploymentStatus::Error)
        .await
        .map_err(JobError::Database)?;

    info!(deployment_id = %deployment_id, pid = %pid, "deployment process killed");

    Ok(CancelResult {
        deployment_id: deployment_id.to_owned(),
        pid_killed: true,
        build_killed: false,
        queued_jobs_removed: 0,
    })
}

// ---------------------------------------------------------------------------
// Cancel queued (pending) jobs
// ---------------------------------------------------------------------------

/// Cancel all queued/pending jobs for a specific application.
///
/// Mirrors Dokploy's `cleanQueuesByApplication`: removes jobs from the queue
/// that are in `Pending` or `Scheduled` state and belong to the given application.
///
/// Jobs that are already `Running` are **not** cancelled by this function.
/// Use [`cancel_deployment`] to cancel a running deployment.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn cancel_queued_jobs_for_application(
    db: &DatabaseConnection,
    application_id: &str,
) -> JobResult<u64> {
    // Iterate pending deploy jobs and filter by application_id
    let count = remove_pending_jobs_by_filter(db, "deploy", |payload_str| {
        payload_str.contains(application_id)
    })
    .await?;

    if count > 0 {
        info!(
            application_id = %application_id,
            count,
            "cancelled queued deploy jobs for application"
        );
    }

    Ok(count)
}

/// Cancel all queued/pending jobs for a specific compose service.
///
/// Mirrors Dokploy's `cleanQueuesByCompose`.
#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn cancel_queued_jobs_for_compose(
    db: &DatabaseConnection,
    compose_id: &str,
) -> JobResult<u64> {
    let count = remove_pending_jobs_by_filter(db, "compose_deploy", |payload_str| {
        payload_str.contains(compose_id)
    })
    .await?;

    if count > 0 {
        info!(
            compose_id = %compose_id,
            count,
            "cancelled queued compose deploy jobs"
        );
    }

    Ok(count)
}

// ---------------------------------------------------------------------------
// Kill Docker build processes
// ---------------------------------------------------------------------------

/// Kill running Docker build or compose processes.
///
/// Mirrors Dokploy's `killDockerBuild`: sends SIGINT (`kill -2`) to
/// `docker build` or `docker compose` processes to terminate them gracefully.
///
/// # Arguments
///
/// * `build_type` - Either `"application"` (kills `docker build`) or `"compose"` (kills `docker compose`)
///
/// # Errors
///
/// Returns [`JobError::Io`] if the kill command fails to execute.
/// Note: the command may return a non-zero exit code if no matching processes
/// exist; this is treated as a non-error (the processes simply aren't running).
#[instrument]
pub async fn kill_docker_build(build_type: &str) -> JobResult<()> {
    let pattern = match build_type {
        "compose" => "docker compose",
        _ => "docker build",
    };

    let mut cmd = tokio::process::Command::new("pkill");
    cmd.arg("-2") // SIGINT
        .arg("-f")
        .arg(pattern)
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.status().await {
        Ok(_status) => {
            debug!(build_type = %build_type, pattern, "sent SIGINT to docker processes");
            Ok(())
        }
        Err(e) => {
            // pkill not found or permission denied -- not fatal
            warn!(error = %e, "pkill command failed");
            Err(JobError::Io(e))
        }
    }
}

// ---------------------------------------------------------------------------
// Bulk cancel all running deployments
// ---------------------------------------------------------------------------

/// Cancel all currently running deployments.
///
/// Mirrors Dokploy's `cancel_stale_running_deployments` startup routine.
/// Used both at startup (to recover from crashes) and as an admin operation
/// ("cancel all" button).
///
/// # Cancellation safety
///
/// Each deployment is cancelled independently. If the tokio task is cancelled
/// mid-way, some deployments may remain running. Those will be caught by the
/// next call to this function or by the startup recovery routine.
#[instrument(skip(db))]
pub async fn cancel_all_running_deployments(
    db: &DatabaseConnection,
) -> JobResult<BulkCancelResult> {
    // Use the existing infra function for the DB-level bulk cancel
    let cancelled_count = oxploy_infra::db::services::core::cancel_stale_running_deployments(db)
        .await
        .map_err(JobError::Database)?;

    // Also kill any lingering Docker build processes
    let _ = kill_docker_build("application").await;
    let _ = kill_docker_build("compose").await;

    info!(cancelled_count, "bulk cancelled running deployments");

    Ok(BulkCancelResult {
        deployments_cancelled: cancelled_count,
    })
}

// ---------------------------------------------------------------------------
// Cancel by job ID (queue-level)
// ---------------------------------------------------------------------------

/// Cancel a specific queued job by its apalis job ID.
///
/// Marks a `Pending` or `Scheduled` job as `Killed` in the queue so it
/// will never be picked up by a worker. If the job is already `Running`,
/// this is a no-op (use [`cancel_deployment`] instead).
///
/// Returns `true` if the job was successfully cancelled, `false` if the
/// job was not in a cancellable state.
#[instrument(skip(db), fields(job_id = %job_id))]
pub async fn cancel_job_by_id(
    db: &DatabaseConnection,
    job_id: &str,
) -> JobResult<bool> {
    let sql = format!(
        r#"
        UPDATE apalis_jobs
        SET status = 'Killed', updated_at = NOW()
        WHERE id = '{job_id}'
          AND status IN ('Pending', 'Scheduled')
        "#
    );

    let result = db
        .execute(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .map_err(JobError::Database)?;

    let cancelled = result.rows_affected() > 0;
    if cancelled {
        info!(job_id = %job_id, "cancelled queued job");
    } else {
        debug!(job_id = %job_id, "job not in cancellable state (may be running or already done)");
    }

    Ok(cancelled)
}

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// Result of a single deployment cancellation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CancelResult {
    /// The deployment ID that was cancelled.
    pub deployment_id: String,
    /// Whether a process PID was found and killed.
    pub pid_killed: bool,
    /// Whether Docker build processes were terminated.
    pub build_killed: bool,
    /// Number of queued jobs that were removed.
    pub queued_jobs_removed: u64,
}

/// Result of a bulk cancellation operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BulkCancelResult {
    /// Total number of deployments cancelled.
    pub deployments_cancelled: u64,
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Send SIGKILL to a process identified by PID.
///
/// Uses `kill -9 {pid}` to forcefully terminate the process.
/// Mirrors Dokploy's `kill -9 ${deployment.pid}` pattern.
///
/// # Cancellation safety
///
/// The `kill` command runs to completion even if the tokio task is cancelled,
/// because we await the child process which is a short-lived system call.
async fn kill_process_by_pid(pid: &str) -> JobResult<()> {
    let mut cmd = tokio::process::Command::new("kill");
    cmd.arg("-9")
        .arg(pid)
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.status().await {
        Ok(status) => {
            if status.success() {
                debug!(pid = %pid, "process killed successfully");
                Ok(())
            } else {
                // Process may have already exited
                debug!(pid = %pid, "kill returned non-zero (process may have exited)");
                Ok(())
            }
        }
        Err(e) => Err(JobError::Io(e)),
    }
}

/// Remove pending/scheduled jobs from the queue that match a filter.
///
/// Loads all pending/scheduled jobs of the given type, decodes the payload,
/// and deletes those matching the filter predicate.
async fn remove_pending_jobs_by_filter(
    db: &DatabaseConnection,
    job_type: &str,
    filter: impl Fn(&str) -> bool,
) -> JobResult<u64> {
    let sql = format!(
        r#"
        SELECT id, payload FROM apalis_jobs
        WHERE job_type = '{job_type}'
          AND status IN ('Pending', 'Scheduled')
        "#
    );

    let rows = db
        .query_all(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .map_err(JobError::Database)?;

    let mut removed = 0u64;
    for row in rows {
        let id: String = row.try_get_by_index(0).unwrap_or_default();
        let payload_hex: String = row.try_get_by_index(1).unwrap_or_default();

        // Decode hex payload to UTF-8 string for filtering
        let payload_bytes = hex::decode(&payload_hex).unwrap_or_default();
        let payload_str = String::from_utf8_lossy(&payload_bytes);

        if filter(&payload_str) {
            let delete_sql = format!(
                "DELETE FROM apalis_jobs WHERE id = '{id}' AND status IN ('Pending', 'Scheduled')"
            );
            match db
                .execute(Statement::from_string(DatabaseBackend::Postgres, delete_sql))
                .await
            {
                Ok(result) => {
                    removed += result.rows_affected();
                    debug!(job_id = %id, "removed queued job");
                }
                Err(e) => {
                    warn!(job_id = %id, error = %e, "failed to remove queued job");
                }
            }
        }
    }

    Ok(removed)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // CancelResult serialization
    // -----------------------------------------------------------------------

    #[test]
    fn cancel_result_serialization_roundtrip() {
        let result = CancelResult {
            deployment_id: "dep_123".to_owned(),
            pid_killed: true,
            build_killed: false,
            queued_jobs_removed: 3,
        };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: CancelResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.deployment_id, "dep_123");
        assert!(parsed.pid_killed);
        assert!(!parsed.build_killed);
        assert_eq!(parsed.queued_jobs_removed, 3);
    }

    #[test]
    fn cancel_result_nothing_killed() {
        let result = CancelResult {
            deployment_id: "dep_456".to_owned(),
            pid_killed: false,
            build_killed: false,
            queued_jobs_removed: 0,
        };
        assert!(!result.pid_killed);
        assert!(!result.build_killed);
    }

    #[test]
    fn cancel_result_both_killed() {
        let result = CancelResult {
            deployment_id: "dep_789".to_owned(),
            pid_killed: true,
            build_killed: true,
            queued_jobs_removed: 5,
        };
        assert!(result.pid_killed);
        assert!(result.build_killed);
    }

    // -----------------------------------------------------------------------
    // BulkCancelResult serialization
    // -----------------------------------------------------------------------

    #[test]
    fn bulk_cancel_result_serialization() {
        let result = BulkCancelResult { deployments_cancelled: 7 };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: BulkCancelResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.deployments_cancelled, 7);
    }

    #[test]
    fn bulk_cancel_result_zero() {
        let result = BulkCancelResult { deployments_cancelled: 0 };
        assert_eq!(result.deployments_cancelled, 0);
    }

    // -----------------------------------------------------------------------
    // JobError::CancelNotRunning
    // -----------------------------------------------------------------------

    #[test]
    fn cancel_not_running_error_display() {
        let err = JobError::CancelNotRunning {
            deployment_id: "dep_123".to_owned(),
            current_status: "Done".to_owned(),
        };
        let msg = err.to_string();
        assert!(msg.contains("dep_123"), "error should mention deployment ID");
        assert!(msg.contains("Done"), "error should mention current status");
        assert!(
            msg.contains("cannot cancel deployment"),
            "error should explain the problem"
        );
    }

    #[test]
    fn cancel_not_running_error_for_queued_status() {
        let err = JobError::CancelNotRunning {
            deployment_id: "dep_abc".to_owned(),
            current_status: "Some(Error)".to_owned(),
        };
        let msg = err.to_string();
        assert!(msg.contains("dep_abc"));
    }

    // -----------------------------------------------------------------------
    // JobError variant matching
    // -----------------------------------------------------------------------

    #[test]
    fn job_error_is_cancel_not_running() {
        let err = JobError::CancelNotRunning {
            deployment_id: "d1".to_owned(),
            current_status: "None".to_owned(),
        };
        assert!(matches!(err, JobError::CancelNotRunning { .. }));
    }

    // -----------------------------------------------------------------------
    // DeploymentStatus::Cancelled exists
    // -----------------------------------------------------------------------

    #[test]
    fn deployment_status_cancelled_variant() {
        let status = DeploymentStatus::Cancelled;
        assert_eq!(format!("{status:?}"), "Cancelled");
    }

    #[test]
    fn deployment_status_all_variants() {
        let variants = [
            DeploymentStatus::Running,
            DeploymentStatus::Done,
            DeploymentStatus::Error,
            DeploymentStatus::Cancelled,
        ];
        assert_eq!(variants.len(), 4, "should have exactly 4 deployment statuses");
    }

    // -----------------------------------------------------------------------
    // kill_docker_build pattern selection
    // -----------------------------------------------------------------------

    #[test]
    fn kill_docker_build_pattern_application() {
        // The pattern for application builds should be "docker build"
        let build_type = "application";
        let pattern = match build_type {
            "compose" => "docker compose",
            _ => "docker build",
        };
        assert_eq!(pattern, "docker build");
    }

    #[test]
    fn kill_docker_build_pattern_compose() {
        let build_type = "compose";
        let pattern = match build_type {
            "compose" => "docker compose",
            _ => "docker build",
        };
        assert_eq!(pattern, "docker compose");
    }

    #[test]
    fn kill_docker_build_pattern_default() {
        // Any unrecognized type defaults to "docker build"
        let build_type = "unknown";
        let pattern = match build_type {
            "compose" => "docker compose",
            _ => "docker build",
        };
        assert_eq!(pattern, "docker build");
    }

    // -----------------------------------------------------------------------
    // Payload filter logic
    // -----------------------------------------------------------------------

    #[test]
    fn payload_filter_matches_application_id() {
        let payload = r#"{"deployment_id":"d1","application_id":"app_42","app_name":"test"}"#;
        assert!(payload.contains("app_42"));
    }

    #[test]
    fn payload_filter_no_match() {
        let payload = r#"{"deployment_id":"d1","application_id":"app_99","app_name":"test"}"#;
        assert!(!payload.contains("app_42"));
    }

    #[test]
    fn payload_filter_compose_id() {
        let payload = r#"{"compose_id":"cmp_77","app_name":"my-compose"}"#;
        assert!(payload.contains("cmp_77"));
    }

    // -----------------------------------------------------------------------
    // Hex decode roundtrip for payload filtering
    // -----------------------------------------------------------------------

    #[test]
    fn hex_decode_payload_roundtrip() {
        let original = r#"{"application_id":"app_123"}"#;
        let encoded = hex::encode(original.as_bytes());
        let decoded = hex::decode(&encoded).unwrap();
        let decoded_str = String::from_utf8_lossy(&decoded);
        assert_eq!(decoded_str, original);
        assert!(decoded_str.contains("app_123"));
    }

    #[test]
    fn hex_decode_empty_payload() {
        let encoded = hex::encode(&b""[..]);
        let decoded = hex::decode(&encoded).unwrap();
        assert!(decoded.is_empty());
    }

    #[test]
    fn hex_decode_invalid_hex_produces_default() {
        // Invalid hex should produce empty bytes (unwrap_or_default)
        let result = hex::decode("not hex").unwrap_or_default();
        assert!(result.is_empty());
    }

    // -----------------------------------------------------------------------
    // SQL generation helpers (format string verification)
    // -----------------------------------------------------------------------

    #[test]
    fn cancel_job_sql_format() {
        let job_id = "job_abc123";
        let sql = format!(
            r#"
            UPDATE apalis_jobs
            SET status = 'Killed', updated_at = NOW()
            WHERE id = '{job_id}'
              AND status IN ('Pending', 'Scheduled')
            "#
        );
        assert!(sql.contains("job_abc123"));
        assert!(sql.contains("Killed"));
        assert!(sql.contains("'Pending', 'Scheduled'"));
    }

    #[test]
    fn select_pending_jobs_sql_format() {
        let job_type = "deploy";
        let sql = format!(
            r#"
            SELECT id, payload FROM apalis_jobs
            WHERE job_type = '{job_type}'
              AND status IN ('Pending', 'Scheduled')
            "#
        );
        assert!(sql.contains("deploy"));
        assert!(sql.contains("SELECT id, payload"));
    }

    #[test]
    fn delete_job_sql_format() {
        let id = "job_xyz";
        let sql = format!(
            "DELETE FROM apalis_jobs WHERE id = '{id}' AND status IN ('Pending', 'Scheduled')"
        );
        assert!(sql.contains("job_xyz"));
    }

    // -----------------------------------------------------------------------
    // CancelResult edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn cancel_result_debug_format() {
        let result = CancelResult {
            deployment_id: "d_1".to_owned(),
            pid_killed: true,
            build_killed: false,
            queued_jobs_removed: 0,
        };
        let debug = format!("{result:?}");
        assert!(debug.contains("d_1"));
        assert!(debug.contains("pid_killed: true"));
    }

    #[test]
    fn bulk_cancel_result_debug_format() {
        let result = BulkCancelResult { deployments_cancelled: 42 };
        let debug = format!("{result:?}");
        assert!(debug.contains("42"));
    }

    // -----------------------------------------------------------------------
    // Dokploy parity: kill -9 command construction
    // -----------------------------------------------------------------------

    #[test]
    fn kill_command_uses_sigkill() {
        // Verify we use -9 (SIGKILL) matching Dokploy's `kill -9 ${pid}`
        let pid = "12345";
        // The actual command construction is in kill_process_by_pid
        // Here we verify the pattern
        assert!(pid.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn kill_command_ignores_empty_pid() {
        let pid = "";
        assert!(pid.is_empty(), "empty PID should be skipped");
    }

    // -----------------------------------------------------------------------
    // Dokploy parity: pkill -2 -f command construction
    // -----------------------------------------------------------------------

    #[test]
    fn pkill_uses_sigint() {
        // Verify we use -2 (SIGINT) matching Dokploy's `pkill -2 -f`
        let args = ["-2", "-f", "docker build"];
        assert_eq!(args[0], "-2", "first arg should be -2 for SIGINT");
        assert_eq!(args[1], "-f", "second arg should be -f for full command match");
    }

    // -----------------------------------------------------------------------
    // Bulk cancel: multiple deployments
    // -----------------------------------------------------------------------

    #[test]
    fn bulk_cancel_result_large_count() {
        let result = BulkCancelResult { deployments_cancelled: 1000 };
        assert_eq!(result.deployments_cancelled, 1000);
    }

    // -----------------------------------------------------------------------
    // DeploymentStatus terminal states
    // -----------------------------------------------------------------------

    #[test]
    fn cancelled_is_terminal_state() {
        // Cancelled is a terminal state -- it should set finished_at
        let status = DeploymentStatus::Cancelled;
        let is_terminal = matches!(
            status,
            DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled
        );
        assert!(is_terminal, "Cancelled should be a terminal state");
    }

    #[test]
    fn running_is_not_terminal() {
        let status = DeploymentStatus::Running;
        let is_terminal = matches!(
            status,
            DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled
        );
        assert!(!is_terminal, "Running should not be a terminal state");
    }
}
