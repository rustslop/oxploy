//! Patching a server (SRV-010 to SRV-012): the daily check of the updates
//! waiting on every server, and the jobs that update packages and that
//! reboot one.
//!
//! The check runs once a day on every server that has a row, and keeps what
//! it found on the row. The channels are told when the number of updates
//! waiting changes and when the check of a server starts failing, not on
//! every run that finds the same updates.
//!
//! Updating packages and rebooting are jobs of their own kinds, so that both
//! wait in `job` for a worker and what they did is kept in the task history.
//! Each writes a log under the data directory, read back through
//! `GET /servers/{id}/security/jobs/{job_id}/logs`. A reboot waits until SSH
//! answers again from another boot, and until Docker answers after it.
//!
//! Maps to: `coolify/app/Jobs/ServerPatchCheckJob.php`

use std::path::{Path, PathBuf};
use std::time::Instant;

use bollard::models::ContainerSummaryStateEnum;
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::find_all_servers;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::context::configured_known_hosts_path;
use oxploy_infra::server::patching::{
    self as tools, PendingUpdates, REBOOT_PROBE_INTERVAL, REBOOT_TIMEOUT,
};
use oxploy_infra::server::security::SecurityError;
use oxploy_infra::server::{ServerContext, is_local_server_id};
use oxploy_infra::ssh::SshPool;
use oxploy_notifications::NotificationEvent;
use sea_orm::{DatabaseConnection, EntityTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::queue::{Actor, NewJob, QueueError};
use crate::{JobError, JobResult, notify_event};

impl From<SecurityError> for JobError {
    fn from(err: SecurityError) -> Self {
        match err {
            SecurityError::Infra(e) => Self::Infra(e),
            other => Self::Other(other.to_string()),
        }
    }
}

/// When the check runs: every day, twenty-five past six. It is not tied to
/// the zone of the instance, as nothing of it is shown as a time on a clock.
pub const CHECK_CRON: &str = "0 25 6 * * *";

/// The directory under the data directory where the logs of these jobs go,
/// in a directory of the server's own.
pub const LOG_DIR: &str = "logs/servers";

/// Job payload: update one package on a server, or every one where `package`
/// is `None`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerUpdateJob {
    /// The server; `None` for the local host.
    pub server_id: Option<String>,
    /// The package to update; `None` for every package.
    pub package: Option<String>,
    /// The data directory of the instance, where the log goes.
    pub data_dir: String,
}

/// What became of an update.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateResult {
    /// The package that was updated; `None` for every package.
    pub package: Option<String>,
    /// Whether the package manager ended without an error.
    pub succeeded: bool,
    /// Its exit code.
    pub exit_code: i32,
    /// The updates still waiting afterwards.
    pub remaining_updates: usize,
    /// Whether the server asks for a reboot afterwards.
    pub reboot_required: bool,
}

/// Job payload: reboot a server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerRebootJob {
    /// The server.
    pub server_id: String,
    /// The data directory of the instance, where the log goes.
    pub data_dir: String,
}

/// What became of a reboot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RebootResult {
    /// The time the kernel had started before, in seconds since the epoch;
    /// `None` where it could not be read.
    pub boot_before: Option<i64>,
    /// The time the kernel started after the reboot.
    pub boot_after: Option<i64>,
    /// How many seconds passed until SSH answered again.
    pub ssh_back_after_secs: u64,
    /// How many seconds passed until Docker answered; `None` where it never
    /// did.
    pub docker_back_after_secs: Option<u64>,
    /// The containers on the server afterwards.
    pub containers_total: usize,
    /// Those of them that run.
    pub containers_running: usize,
}

/// Put the update of packages on a server on the queue.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = ?job.server_id, package = ?job.package))]
pub async fn enqueue_update(
    db: &DatabaseConnection,
    job: &ServerUpdateJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let target = job.package.as_deref().map_or_else(
        || "packages:update:all".to_owned(),
        |package| format!("packages:update:{package}"),
    );
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::ServerUpdate, job, job.server_id.as_deref(), actor)?.target(target),
    )
    .await?;
    Ok(queued.id)
}

/// Put the reboot of a server on the queue.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn enqueue_reboot(
    db: &DatabaseConnection,
    job: &ServerRebootJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::ServerReboot, job, Some(&job.server_id), actor)?.target("reboot"),
    )
    .await?;
    Ok(queued.id)
}

/// The log of one job: a file under [`LOG_DIR`], in a directory of the
/// server's own.
#[derive(Debug, Clone)]
pub struct JobLog {
    path: PathBuf,
}

impl JobLog {
    /// The log of `job_id` on `server_id`; the local host logs under `local`.
    /// The name of the file is the id the queue gave the job, which is why
    /// nothing of a request ever reaches the path.
    ///
    /// # Errors
    ///
    /// [`JobError::Other`] where the job carries no data directory, or the
    /// id of the job is not one.
    pub fn new(data_dir: &str, server_id: Option<&str>, job_id: &str) -> JobResult<Self> {
        if data_dir.is_empty() {
            return Err(JobError::Other("the job carries no data directory".to_owned()));
        }
        if job_id.is_empty() || !job_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(JobError::Other("the job has no id its log can be named by".to_owned()));
        }
        let place =
            server_id.filter(|id| !id.is_empty()).map_or_else(|| "local".to_owned(), str::to_owned);
        Ok(Self {
            path: Path::new(data_dir).join(LOG_DIR).join(place).join(format!("{job_id}.log")),
        })
    }

    /// Where the log is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append `text` to the log, making its directory where it is missing.
    pub async fn write(&self, text: &str) {
        use tokio::io::AsyncWriteExt as _;
        if let Some(parent) = self.path.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            warn!(path = %parent.display(), error = %e, "could not create the directory of a job log");
            return;
        }
        let Ok(mut file) =
            tokio::fs::OpenOptions::new().create(true).append(true).open(&self.path).await
        else {
            warn!(path = %self.path.display(), "could not open a job log");
            return;
        };
        let mut line = text.to_owned();
        line.push('\n');
        let _ = file.write_all(line.as_bytes()).await;
        // why: a tokio file ends a write on another thread, and only a flush waits for it.
        let _ = file.flush().await;
    }

    /// Append what a command wrote to the log, each stream as it came.
    pub async fn output(&self, stdout: &str, stderr: &str) {
        if !stdout.trim().is_empty() {
            self.write(stdout.trim_end()).await;
        }
        if !stderr.trim().is_empty() {
            self.write(stderr.trim_end()).await;
        }
    }
}

/// `the local host`, or the id of the server.
fn place(server_id: Option<&str>) -> String {
    if is_local_server_id(server_id) {
        "the local host".to_owned()
    } else {
        server_id.unwrap_or_default().to_owned()
    }
}

/// Run the update: update, then read what is still waiting.
///
/// # Errors
///
/// When the server cannot be reached, has no package manager this reads, is
/// asked for one package where only a full upgrade is supported, or the
/// package manager ended with an error.
#[instrument(skip_all, fields(server_id = ?job.server_id, package = ?job.package))]
pub async fn run_update(
    db: &DatabaseConnection,
    job_id: &str,
    job: &ServerUpdateJob,
) -> JobResult<UpdateResult> {
    let ctx = ServerContext::resolve(db, job.server_id.as_deref()).await?;
    let updated = Box::pin(update(db, &ctx, job_id, job)).await;
    ctx.close().await;
    updated
}

async fn update(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    job_id: &str,
    job: &ServerUpdateJob,
) -> JobResult<UpdateResult> {
    let log = JobLog::new(&job.data_dir, job.server_id.as_deref(), job_id)?;
    let what = job.package.as_deref().unwrap_or("every package");
    log.write(&format!("Updating {what} on {}", place(job.server_id.as_deref()))).await;
    let output = match tools::update(ctx, job.package.as_deref()).await {
        Ok(output) => output,
        Err(e) => {
            log.write(&format!("The update did not start: {e}")).await;
            return Err(JobError::Other(format!("the update of {what} did not start: {e}")));
        }
    };
    log.output(&output.stdout, &output.stderr).await;
    log.write(&format!("The package manager ended with exit code {}", output.exit_code)).await;
    let succeeded = output.exit_code == 0;
    // What is still waiting is read whether or not the package manager ended
    // well: an upgrade that stopped halfway leaves its own state behind.
    let (remaining_updates, reboot_required) = match tools::check_updates(ctx).await {
        Ok(waiting) => {
            if let Err(e) = keep(db, ctx.server_id(), Ok(&waiting)).await {
                warn!(error = %e, "the check after the update could not be kept");
            }
            log.write(&format!(
                "{} update(s) still waiting{}",
                waiting.total_updates,
                if waiting.reboot_required { ", and the server asks for a reboot" } else { "" }
            ))
            .await;
            (waiting.total_updates, waiting.reboot_required)
        }
        Err(e) => {
            log.write(&format!("The updates waiting could not be read afterwards: {e}")).await;
            (0, false)
        }
    };
    info!(
        package = ?job.package,
        exit_code = output.exit_code,
        remaining = remaining_updates,
        "packages updated on a server"
    );
    if !succeeded {
        return Err(JobError::Other(format!(
            "the update of {what} ended with exit code {}: the log of the job says why",
            output.exit_code
        )));
    }
    Ok(UpdateResult {
        package: job.package.clone(),
        succeeded,
        exit_code: output.exit_code,
        remaining_updates,
        reboot_required,
    })
}

/// Read the updates waiting on `ctx`.
async fn read_waiting(ctx: &ServerContext) -> Result<PendingUpdates, JobError> {
    Ok(tools::check_updates(ctx).await?)
}

/// Keep what a check found on the row of `server_id`. The local host has no
/// row, so nothing is kept for it.
///
/// # Errors
///
/// When the row cannot be written, or the result cannot be encoded.
pub async fn keep(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    found: Result<&PendingUpdates, &str>,
) -> JobResult<()> {
    let Some(id) = server_id.filter(|id| !is_local_server_id(Some(id))) else {
        return Ok(());
    };
    let mut row = server::ActiveModel { server_id: Set(id.to_owned()), ..Default::default() };
    match found {
        Ok(waiting) => {
            row.patch_check_result = Set(Some(
                serde_json::to_value(waiting).map_err(|e| JobError::Other(e.to_string()))?,
            ));
            row.patch_check_error =
                Set(if waiting.check_succeeded { None } else { waiting.error.clone() });
        }
        Err(reason) => {
            row.patch_check_result = Set(None);
            row.patch_check_error = Set(Some(reason.to_owned()));
        }
    }
    row.patch_checked_at = Set(Some(time::OffsetDateTime::now_utc().unix_timestamp()));
    server::Entity::update(row).exec(db).await?;
    Ok(())
}

/// Run the reboot: start it, then wait for SSH from another boot and for
/// Docker after it.
///
/// # Errors
///
/// When the server cannot be reached, the reboot could not be started, or
/// the server did not answer again in time.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn run_reboot(
    db: &DatabaseConnection,
    job_id: &str,
    job: &ServerRebootJob,
) -> JobResult<RebootResult> {
    if is_local_server_id(Some(&job.server_id)) {
        return Err(JobError::Other(
            "the local host cannot be rebooted from here: the reboot would end the job that waits for it"
                .to_owned(),
        ));
    }
    let log = JobLog::new(&job.data_dir, Some(&job.server_id), job_id)?;
    let ctx = ServerContext::resolve(db, Some(&job.server_id)).await?;
    let before = match tools::boot_time(&ctx).await {
        Ok(before) => before,
        Err(e) => {
            log.write(&format!("The boot time could not be read: {e}")).await;
            None
        }
    };
    let started = tools::reboot(&ctx).await;
    ctx.close().await;
    if let Err(e) = started {
        log.write(&format!("The reboot could not be started: {e}")).await;
        return Err(JobError::Other(format!("the reboot could not be started: {e}")));
    }
    log.write(&format!(
        "The reboot is started{}",
        before.map_or_else(String::new, |b| format!("; the kernel had started at {b}"))
    ))
    .await;

    let started_at = Instant::now();
    // Where the boot time could not be read before, the server counts as back
    // once it failed to answer and answers again.
    let mut saw_down = false;
    let mut boot_after = None;
    let ssh_back_after_secs = loop {
        if started_at.elapsed() >= REBOOT_TIMEOUT {
            let reason = format!(
                "the server did not answer again within {} seconds after the reboot was started",
                REBOOT_TIMEOUT.as_secs()
            );
            log.write(&reason).await;
            return Err(JobError::Other(reason));
        }
        tokio::time::sleep(REBOOT_PROBE_INTERVAL).await;
        match ssh_boot_time(db, &job.server_id).await {
            Ok(Some(now)) if before.is_none_or(|old| now != old) => {
                boot_after = Some(now);
                break started_at.elapsed().as_secs();
            }
            Ok(_) if before.is_none() && saw_down => break started_at.elapsed().as_secs(),
            Ok(_) => {}
            Err(()) => saw_down = true,
        }
    };
    log.write(&format!("SSH answered again after {ssh_back_after_secs} seconds")).await;

    let docker_started = Instant::now();
    let (docker_back_after_secs, containers) = loop {
        if docker_started.elapsed() >= REBOOT_TIMEOUT {
            log.write(&format!(
                "Docker did not answer within {} seconds after SSH came back",
                REBOOT_TIMEOUT.as_secs()
            ))
            .await;
            break (None, (0, 0));
        }
        if let Ok(ctx) = ServerContext::resolve(db, Some(&job.server_id)).await
            && let Ok((total, running)) = docker_ready(&ctx).await
        {
            let docker_back_after_secs = docker_started.elapsed().as_secs();
            log.write(&format!(
                "Docker answered after {docker_back_after_secs} seconds; {running} of {total} container(s) run"
            ))
            .await;
            // The server was asked to reboot by an update it has finished
            // now: read again, so that the row says so no longer.
            if let Ok(waiting) = read_waiting(&ctx).await
                && let Err(e) = keep(db, ctx.server_id(), Ok(&waiting)).await
            {
                warn!(error = %e, "the check after the reboot could not be kept");
            }
            ctx.close().await;
            break (Some(docker_back_after_secs), (total, running));
        }
        tokio::time::sleep(REBOOT_PROBE_INTERVAL).await;
    };
    info!(
        ssh_back_after_secs,
        docker_back_after_secs = ?docker_back_after_secs,
        running = containers.1,
        "a server was rebooted"
    );
    Ok(RebootResult {
        boot_before: before,
        boot_after,
        ssh_back_after_secs,
        docker_back_after_secs,
        containers_total: containers.0,
        containers_running: containers.1,
    })
}

/// The boot time of `server_id` read over a session opened for that alone, so
/// that a session held from before a reboot says nothing about it.
async fn ssh_boot_time(db: &DatabaseConnection, server_id: &str) -> Result<Option<i64>, ()> {
    let client = SshPool::global()
        .connect_unpooled_for_server(db, server_id, &configured_known_hosts_path())
        .await
        .map_err(|_| ())?;
    let boot = client
        .execute_command("sed -n 's/^btime //p' /proc/stat | head -n 1")
        .await
        .ok()
        .filter(|out| out.exit_code == 0)
        .and_then(|out| out.stdout.trim().parse::<i64>().ok());
    client.disconnect().await;
    Ok(boot)
}

/// Whether Docker answers on `ctx`, and how many containers it has and how
/// many of them run.
async fn docker_ready(ctx: &ServerContext) -> Result<(usize, usize), InfraError> {
    ctx.docker().ping().await?;
    let containers = ctx.docker().list_containers().await?;
    let running = containers
        .iter()
        .filter(|c| matches!(c.state, Some(ContainerSummaryStateEnum::RUNNING)))
        .count();
    Ok((containers.len(), running))
}

/// Check the updates waiting on every server that has a row, keep what was
/// found on each, and tell the channels of a change.
#[instrument(skip_all)]
pub async fn check_pass(db: &DatabaseConnection) {
    let servers = match find_all_servers(db).await {
        Ok(servers) => servers,
        Err(e) => {
            warn!(error = %e, "the check of the updates waiting could not read the servers");
            return;
        }
    };
    let mut changed = 0usize;
    for server in &servers {
        if Box::pin(check_one(db, server)).await {
            changed += 1;
        }
    }
    info!(servers = servers.len(), changed, "checked the updates waiting on every server");
}

/// Check one server. Returns `true` when the channels were told.
async fn check_one(db: &DatabaseConnection, server: &server::Model) -> bool {
    let id = server.server_id.as_str();
    let previous_total = server
        .patch_check_result
        .as_ref()
        .and_then(|found| found.get("total_updates"))
        .and_then(serde_json::Value::as_u64);
    let previous_failed = server.patch_check_error.is_some();
    let ctx = match ServerContext::resolve(db, Some(id)).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let reason = e.to_string();
            if let Err(e) = keep(db, Some(id), Err(&reason)).await {
                warn!(server_id = id, error = %e, "the result of the check could not be kept");
            }
            if previous_failed {
                return false;
            }
            notify(db, server, Err(&format!("The updates waiting could not be checked: {reason}")))
                .await;
            return true;
        }
    };
    let found = tools::check_updates(&ctx).await;
    ctx.close().await;
    match found {
        Ok(waiting) => {
            if let Err(e) = keep(db, Some(id), Ok(&waiting)).await {
                warn!(server_id = id, error = %e, "the result of the check could not be kept");
            }
            if !waiting.check_succeeded {
                if previous_failed {
                    return false;
                }
                let reason = waiting.error.clone().unwrap_or_default();
                notify(
                    db,
                    server,
                    Err(&format!("The updates waiting could not be read: {reason}")),
                )
                .await;
                return true;
            }
            let total = waiting.total_updates as u64;
            if waiting.total_updates > 0 && previous_total != Some(total) {
                notify(db, server, Ok(&waiting)).await;
                return true;
            }
            false
        }
        Err(e) => {
            let reason = e.to_string();
            if let Err(e) = keep(db, Some(id), Err(&reason)).await {
                warn!(server_id = id, error = %e, "the result of the check could not be kept");
            }
            if previous_failed {
                return false;
            }
            notify(db, server, Err(&format!("The updates waiting could not be checked: {reason}")))
                .await;
            true
        }
    }
}

/// Tell the channels subscribed to it what the check of `server` found.
async fn notify(
    db: &DatabaseConnection,
    server: &server::Model,
    found: Result<&PendingUpdates, &str>,
) {
    let name = server.name.as_str();
    let message = match found {
        Ok(waiting) => oxploy_notifications::fanout::server_updates_pending_message(
            name,
            waiting.total_updates,
            waiting.pending_security_updates.len(),
            waiting.reboot_required,
        ),
        Err(reason) => {
            oxploy_notifications::fanout::server_patch_check_failed_message(name, reason)
        }
    };
    let message = message.server(&server.server_id);
    notify_event(db, NotificationEvent::ServerUpdatesPending, message).await;
}
