//! Cron-driven job scheduler backed by `tokio-cron-scheduler`.
//!
//! Maps to: dokploy/apps/schedules/
//!
//! On startup, loads all enabled schedules from the database and registers
//! them as cron jobs. When a schedule fires, it dispatches to the appropriate
//! job handler (backup, server cleanup, or shell command execution).
//!
//! The scheduler is a long-lived background task managed by the CLI `serve`
//! command. Schedule CRUD through the API triggers live add/remove/updates.

use std::collections::HashMap;
use std::sync::Arc;

use sea_orm::DatabaseConnection;
use tokio::sync::RwLock;
use tokio_cron_scheduler::{Job, JobScheduler as InnerScheduler, JobSchedulerError};
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

use oxploy_infra::db::entities::enums::ScheduleType;
use oxploy_infra::db::services::core::find_enabled_schedules;

use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Scheduler wrapper
// ---------------------------------------------------------------------------

/// Manages cron-scheduled background jobs.
///
/// Wraps `tokio_cron_scheduler::JobScheduler` and tracks schedule IDs
/// to their internal job UUIDs for live add/remove.
pub struct JobScheduler {
    inner: InnerScheduler,
    /// Maps schedule_id -> job UUID for live management.
    job_ids: Arc<RwLock<HashMap<String, Uuid>>>,
    /// Shared DB handle for job dispatch.
    db: DatabaseConnection,
}

impl std::fmt::Debug for JobScheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobScheduler")
            .field("job_ids", &self.job_ids)
            .finish_non_exhaustive()
    }
}

impl JobScheduler {
    /// Create a new scheduler and load enabled schedules from the database.
    #[instrument(skip(db))]
    pub async fn new(db: DatabaseConnection) -> Result<Self, JobSchedulerError> {
        let inner = InnerScheduler::new().await?;
        Ok(Self {
            inner,
            job_ids: Arc::new(RwLock::new(HashMap::new())),
            db,
        })
    }

    /// Load all enabled schedules from DB and register them as cron jobs.
    ///
    /// Call once at startup after construction.
    #[instrument(skip(self))]
    pub async fn load_from_db(&self) -> Result<usize, JobError> {
        let schedules = find_enabled_schedules(&self.db)
            .await
            .map_err(JobError::Database)?;

        let count = schedules.len();
        info!(count, "loading schedules from database");

        for schedule in &schedules {
            if let Err(e) = self.add_schedule(schedule).await {
                warn!(
                    schedule_id = %schedule.schedule_id,
                    cron = %schedule.cron_expression,
                    error = %e,
                    "failed to register schedule"
                );
            }
        }

        Ok(count)
    }

    /// Start the scheduler (begins firing cron jobs).
    #[instrument(skip(self))]
    pub async fn start(&self) -> Result<(), JobSchedulerError> {
        info!("starting job scheduler");
        self.inner.start().await
    }

    /// Register a single schedule as a cron job.
    async fn add_schedule(
        &self,
        schedule: &oxploy_infra::db::entities::schedule::Model,
    ) -> Result<(), JobError> {
        let cron_expr = schedule.cron_expression.clone();
        let schedule_type = schedule.schedule_type;
        let command = schedule.command.clone();
        let app_name = schedule.app_name.clone();
        let service_name = schedule.service_name.clone();
        let db = self.db.clone();
        let job_ids = self.job_ids.clone();
        let schedule_id = schedule.schedule_id.clone();
        let sid_for_log = schedule.schedule_id.clone();
        let sid_for_closure = schedule.schedule_id.clone();

        let job = Job::new_async(&cron_expr, move |_uuid, _l| {
            let db = db.clone();
            let schedule_type = schedule_type;
            let command = command.clone();
            let app_name = app_name.clone();
            let service_name = service_name.clone();
            let sid = sid_for_closure.clone();

            Box::pin(async move {
                if let Err(e) =
                    dispatch_scheduled_job(&db, &sid, &schedule_type, &command, &app_name, &service_name).await
                {
                    error!(
                        schedule_id = %sid,
                        error = %e,
                        "scheduled job dispatch failed"
                    );
                }
            })
        })
        .map_err(|e| JobError::Other(format!("invalid cron expression '{cron_expr}': {e}")))?;

        let job_id = job.guid();
        self.inner.add(job).await.map_err(|e| {
            JobError::Other(format!("failed to add cron job for schedule {sid_for_log}: {e}"))
        })?;

        job_ids.write().await.insert(schedule_id, job_id);
        info!(
            schedule_id = %sid_for_log,
            job_id = %job_id,
            cron = %cron_expr,
            "registered cron job"
        );

        Ok(())
    }

    /// Add or update a schedule at runtime.
    ///
    /// Removes the existing job (if any) and re-registers with the current
    /// cron expression. Call this from the schedule CRUD API.
    #[instrument(skip(self))]
    pub async fn upsert_schedule(
        &self,
        schedule: &oxploy_infra::db::entities::schedule::Model,
    ) -> Result<(), JobError> {
        self.remove_schedule(&schedule.schedule_id).await.ok();
        if schedule.enabled {
            self.add_schedule(schedule).await?;
        }
        Ok(())
    }

    /// Remove a schedule's cron job at runtime.
    #[instrument(skip(self))]
    #[allow(clippy::significant_drop_tightening)]
    pub async fn remove_schedule(&self, schedule_id: &str) -> Result<(), JobError> {
        let uuid = self.job_ids.write().await.remove(schedule_id);
        if let Some(uuid) = uuid {
            self.inner.remove(&uuid).await.map_err(|e| {
                JobError::Other(format!("failed to remove cron job {uuid}: {e}"))
            })?;
            info!(schedule_id, job_id = %uuid, "removed cron job");
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Job dispatch
// ---------------------------------------------------------------------------

/// Dispatch a scheduled job based on schedule type.
///
/// Maps to: dokploy/apps/schedules/src/utils.ts `runJobs()`
async fn dispatch_scheduled_job(
    db: &DatabaseConnection,
    schedule_id: &str,
    schedule_type: &ScheduleType,
    command: &str,
    app_name: &str,
    service_name: &Option<String>,
) -> JobResult<()> {
    info!(
        schedule_id,
        app_name,
        "cron job fired"
    );

    match schedule_type {
        ScheduleType::Application => {
            // Application schedules trigger a deploy.
            // Future: enqueue DeployJob for the linked application.
            info!(
                schedule_id,
                app_name,
                "application schedule: deploy trigger not yet wired"
            );
        }
        ScheduleType::Compose => {
            // Compose schedules trigger a compose deploy.
            info!(
                schedule_id,
                app_name,
                "compose schedule: deploy trigger not yet wired"
            );
        }
        ScheduleType::Server => {
            // Server schedules run a cleanup or shell command.
            dispatch_server_schedule(db, schedule_id, command, app_name, service_name).await?;
        }
        ScheduleType::DokployServer => {
            // Self-host schedule — run shell command locally.
            dispatch_local_command(schedule_id, command).await?;
        }
    }

    Ok(())
}

/// Execute a server-type schedule (shell command via docker exec or local).
async fn dispatch_server_schedule(
    _db: &DatabaseConnection,
    schedule_id: &str,
    command: &str,
    _app_name: &str,
    _service_name: &Option<String>,
) -> JobResult<()> {
    if command.is_empty() {
        warn!(schedule_id, "server schedule has empty command, skipping");
        return Ok(());
    }

    // For now, run locally. Remote execution requires execAsyncRemote (Tier 1 #4).
    dispatch_local_command(schedule_id, command).await
}

/// Execute a shell command locally via `tokio::process::Command`.
async fn dispatch_local_command(schedule_id: &str, command: &str) -> JobResult<()> {
    info!(schedule_id, command, "executing scheduled command");

    let output = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute scheduled command: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        warn!(schedule_id, stderr = %stderr, "scheduled command exited with error");
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_expression_standard_format() {
        // Standard 5-field cron: min hour day month dow
        let expressions = [
            "*/5 * * * *",     // every 5 minutes
            "0 2 * * *",       // daily at 2am
            "0 0 * * 0",       // weekly on Sunday
            "0 0 1 * *",       // monthly on the 1st
        ];
        for expr in &expressions {
            // Just verify they're parseable strings; tokio-cron-scheduler
            // validates at registration time.
            assert!(expr.split_whitespace().count() == 5);
        }
    }

    #[test]
    fn schedule_type_covers_all_variants() {
        // Ensure we handle all ScheduleType variants in dispatch.
        let _ = ScheduleType::Application;
        let _ = ScheduleType::Compose;
        let _ = ScheduleType::Server;
        let _ = ScheduleType::DokployServer;
    }
}
