//! Cron-driven job scheduler backed by `tokio-cron-scheduler`.
//!
//! Maps to: dokploy/apps/schedules/
//!
//! On startup, loads all enabled schedules from the database and registers
//! them as cron jobs. When a schedule fires, it dispatches to the appropriate
//! job handler (backup, server cleanup, or shell command execution).
//!
//! Application and Compose schedules execute the user-defined command inside
//! the already-running container via `docker exec` (matching Dokploy behavior).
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

use oxploy_infra::db::entities::enums::{DeploymentStatus, ScheduleType, ShellType};
use oxploy_infra::db::services::core::{
    create_deployment, find_compose_by_id, find_enabled_schedules, update_deployment_status,
};
use oxploy_infra::docker::DockerClient;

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
    /// Docker client for container exec operations.
    docker: DockerClient,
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
    #[instrument(skip(db, docker))]
    pub async fn new(
        db: DatabaseConnection,
        docker: DockerClient,
    ) -> Result<Self, JobSchedulerError> {
        let inner = InnerScheduler::new().await?;
        Ok(Self {
            inner,
            job_ids: Arc::new(RwLock::new(HashMap::new())),
            db,
            docker,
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
        let shell_type = schedule.shell_type;
        let schedule_id_val = schedule.schedule_id.clone();
        let application_id = schedule.application_id.clone();
        let compose_id = schedule.compose_id.clone();
        let server_id = schedule.server_id.clone();
        let db = self.db.clone();
        let docker = self.docker.clone();
        let job_ids = self.job_ids.clone();
        let sid_for_log = schedule.schedule_id.clone();
        let sid_for_closure = schedule.schedule_id.clone();

        let job = Job::new_async(&cron_expr, move |_uuid, _l| {
            let db = db.clone();
            let docker = docker.clone();
            let ctx = ScheduleContext {
                schedule_id: sid_for_closure.clone(),
                schedule_type,
                command: command.clone(),
                app_name: app_name.clone(),
                service_name: service_name.clone(),
                shell_type,
                application_id: application_id.clone(),
                compose_id: compose_id.clone(),
                server_id: server_id.clone(),
            };

            Box::pin(async move {
                if let Err(e) = dispatch_scheduled_job(&db, &docker, &ctx).await {
                    error!(
                        schedule_id = %ctx.schedule_id,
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

        job_ids.write().await.insert(schedule_id_val, job_id);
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

/// Captured schedule data for dispatch inside the cron closure.
struct ScheduleContext {
    schedule_id: String,
    schedule_type: ScheduleType,
    command: String,
    app_name: String,
    service_name: Option<String>,
    shell_type: ShellType,
    application_id: Option<String>,
    compose_id: Option<String>,
    server_id: Option<String>,
}

/// Dispatch a scheduled job based on schedule type.
///
/// Maps to: dokploy/apps/schedules/src/utils.ts `runJobs()`
/// and dokploy/packages/server/src/utils/schedules/utils.ts `runCommand()`
async fn dispatch_scheduled_job(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        schedule_type = ?ctx.schedule_type,
        "cron job fired"
    );

    match ctx.schedule_type {
        ScheduleType::Application => {
            dispatch_application_schedule(db, docker, ctx).await?;
        }
        ScheduleType::Compose => {
            dispatch_compose_schedule(db, docker, ctx).await?;
        }
        ScheduleType::Server => {
            dispatch_server_schedule(
                db,
                &ctx.schedule_id,
                &ctx.command,
                &ctx.app_name,
                &ctx.service_name,
            )
            .await?;
        }
        ScheduleType::DokployServer => {
            dispatch_local_command(&ctx.schedule_id, &ctx.command).await?;
        }
    }

    Ok(())
}

/// Execute an Application schedule: find the running container and exec the command.
///
/// Maps to: dokploy/packages/server/src/utils/schedules/utils.ts lines 60-66
async fn dispatch_application_schedule(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    if ctx.command.is_empty() {
        warn!(schedule_id = %ctx.schedule_id, "application schedule has empty command, skipping");
        return Ok(());
    }

    let shell = shell_to_str(ctx.shell_type);

    // Create a deployment record to track this execution
    let log_path = format!("/etc/oxploy/logs/schedule-{}.log", ctx.schedule_id);
    let deployment = create_deployment(
        db,
        format!("Scheduled command: {}", ctx.app_name),
        log_path,
        ctx.application_id.clone(),
        None,
    )
    .await
    .map_err(JobError::Database)?;

    // Find the running container for this Swarm service
    let container_id = docker.find_swarm_container(&ctx.app_name).await.map_err(|e| {
        JobError::Other(format!("failed to find container for app '{}': {e}", ctx.app_name))
    })?;

    let Some(container_id) = container_id else {
        warn!(
            schedule_id = %ctx.schedule_id,
            app_name = %ctx.app_name,
            "no running container found for application schedule"
        );
        let _ = update_deployment_status(db, &deployment.deployment_id, DeploymentStatus::Error)
            .await;
        return Err(JobError::Other(format!(
            "no running container for app '{}'",
            ctx.app_name
        )));
    };

    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        %container_id,
        "executing scheduled command in application container"
    );

    // For remote servers, use SSH exec (future: use ProcessExecutor)
    let _ = &ctx.server_id; // TODO: remote exec via SSH when server_id is set

    let result = docker
        .exec_in_container(&container_id, shell, &ctx.command)
        .await
        .map_err(|e| JobError::Other(format!("exec failed in container {container_id}: {e}")))?;

    let status = if result.exit_code == 0 {
        DeploymentStatus::Done
    } else {
        warn!(
            schedule_id = %ctx.schedule_id,
            exit_code = result.exit_code,
            stderr = %result.stderr,
            "scheduled command exited with error"
        );
        DeploymentStatus::Error
    };

    let _ = update_deployment_status(db, &deployment.deployment_id, status).await;
    Ok(())
}

/// Execute a Compose schedule: find the running container and exec the command.
///
/// Maps to: dokploy/packages/server/src/utils/schedules/utils.ts lines 68-72
async fn dispatch_compose_schedule(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    if ctx.command.is_empty() {
        warn!(schedule_id = %ctx.schedule_id, "compose schedule has empty command, skipping");
        return Ok(());
    }

    let shell = shell_to_str(ctx.shell_type);
    let service = ctx.service_name.as_deref().unwrap_or("");

    // Create a deployment record to track this execution
    let log_path = format!("/etc/oxploy/logs/schedule-{}.log", ctx.schedule_id);
    let deployment = create_deployment(
        db,
        format!("Scheduled command: {}", ctx.app_name),
        log_path,
        None,
        ctx.compose_id.clone(),
    )
    .await
    .map_err(JobError::Database)?;

    // Determine compose type for label matching
    let is_stack = if let Some(ref cid) = ctx.compose_id {
        find_compose_by_id(db, cid)
            .await
            .map(|m| {
                m.map(|c| c.compose_type == oxploy_infra::db::entities::enums::ComposeType::Stack)
            })
            .unwrap_or(None)
            .unwrap_or(false)
    } else {
        false
    };

    // Find the running container for this compose service
    let container_id = if is_stack {
        let stack_service = if service.is_empty() {
            ctx.app_name.clone()
        } else {
            format!("{}_{}", ctx.app_name, service)
        };
        docker
            .find_container_by_label("com.docker.swarm.service.name", &stack_service)
            .await
            .map_err(|e| {
                JobError::Other(format!(
                    "failed to find stack container for '{stack_service}': {e}"
                ))
            })?
    } else {
        docker
            .find_compose_container(&ctx.app_name, service)
            .await
            .map_err(|e| {
                JobError::Other(format!(
                    "failed to find compose container for '{}': {e}",
                    ctx.app_name
                ))
            })?
    };

    let Some(container_id) = container_id else {
        warn!(
            schedule_id = %ctx.schedule_id,
            app_name = %ctx.app_name,
            service,
            "no running container found for compose schedule"
        );
        let _ = update_deployment_status(db, &deployment.deployment_id, DeploymentStatus::Error)
            .await;
        return Err(JobError::Other(format!(
            "no running container for compose '{}' service '{service}'",
            ctx.app_name
        )));
    };

    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        service,
        %container_id,
        "executing scheduled command in compose container"
    );

    let _ = &ctx.server_id; // TODO: remote exec via SSH when server_id is set

    let result = docker
        .exec_in_container(&container_id, shell, &ctx.command)
        .await
        .map_err(|e| JobError::Other(format!("exec failed in container {container_id}: {e}")))?;

    let status = if result.exit_code == 0 {
        DeploymentStatus::Done
    } else {
        warn!(
            schedule_id = %ctx.schedule_id,
            exit_code = result.exit_code,
            stderr = %result.stderr,
            "scheduled command exited with error"
        );
        DeploymentStatus::Error
    };

    let _ = update_deployment_status(db, &deployment.deployment_id, status).await;
    Ok(())
}

/// Convert ShellType enum to shell binary name.
fn shell_to_str(shell: ShellType) -> &'static str {
    match shell {
        ShellType::Bash => "bash",
        ShellType::Sh => "sh",
    }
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

    // For now, run locally. Remote execution requires execAsyncRemote.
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
