//! Cancelling a deployment that is waiting or running (P02.S05).
//!
//! A cancel goes through the queue. [`crate::queue::cancel_jobs`] moves a
//! `queued` job to `cancelled` and a `running` one to `cancel_requested`, and
//! the job's `deployment` row follows. From there it is the worker's: while it
//! runs a job it polls the row, and when the row reads `cancel_requested` it
//! stops the job's [`CancelScope`]. Every process the job started through the
//! scope is then killed with its whole process group, and the directories the
//! job registered are removed once its handler has returned.
//!
//! What a job does with that is its own decision, and a deploy is careful. It
//! stops while it is still preparing: clone, build, push. From the moment it
//! starts replacing the running service it ignores the request and finishes,
//! so a cancel never leaves an application half deployed and the previous
//! version keeps serving.
//!
//! Only the processes this job started are killed, never every `docker build`
//! on the host, and nothing is killed by a pid kept anywhere but the scope.
//!
//! The directories are removed at the end of every job, cancelled or not
//! (P02.S10): a deploy that runs its course leaves its clone under the temp
//! dir otherwise, one full checkout per deployment. A file a job registered
//! goes the same way, such as the private git key of a deploy. A worker that
//! dies ends no job, so what its deploy left under the temp dir is removed by
//! [`recovery::remove_unheld_clones`](crate::recovery::remove_unheld_clones)
//! once no job that names the deployment is held.

use std::future::Future;
use std::path::PathBuf;
use std::process::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use oxploy_infra::db::entities::enums::{CancelSuperseded, JobKind, JobStatus};
use sea_orm::ConnectionTrait;
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tracing::{debug, instrument, warn};

use crate::queue::{self, Cancelled, JobFilter, PreviewScope, QueueError};
use crate::{JobError, JobResult};

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic in the code under the lock left nothing half-written: every
    // use is a push, a remove or a read.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// End the process group `pid` leads, and nothing else.
///
/// [`CancelScope::spawn`] makes each process the leader of a group of its own
/// id, so the group holds that process and the children it started, such as
/// the `docker build` a `nixpacks` build runs.
fn kill_group(pid: u32) {
    // A group id is a pid, which is positive. A value that cannot be one
    // names no group, and must not reach the call: 0 is our own group and a
    // negative one is every process of the user.
    let Ok(group) = i32::try_from(pid) else {
        return;
    };
    if let Err(e) = killpg(Pid::from_raw(group), Signal::SIGKILL)
        && e != nix::errno::Errno::ESRCH
    {
        warn!(pid, error = %e, "could not kill the process group of a cancelled job");
    }
}

/// A process the scope started and has not seen the end of.
#[derive(Debug)]
struct Running<'a> {
    scope: &'a CancelScope,
    pid: u32,
    armed: bool,
}

impl Running<'_> {
    /// The process has ended: its pid can no longer be killed for it.
    fn finish(&mut self) {
        let pid = self.pid;
        locked(&self.scope.processes).retain(|registered| *registered != pid);
        self.armed = false;
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        // Dropped without a wait: the handler's future was abandoned while
        // the process ran. The process is killed here, while it is sure to
        // still be the one the pid names.
        if self.armed {
            kill_group(self.pid);
            self.finish();
        }
    }
}

/// How a running job learns that it was asked to stop, and what it may kill.
///
/// The worker makes one for each claimed job and stops it when the job's row
/// reads `cancel_requested` ([`crate::queue::Worker::run_next`]). A handler:
///
/// - calls [`CancelScope::check`] between steps, which fails with
///   [`JobError::Cancelled`] once the job is to stop;
/// - runs each process it starts through [`CancelScope::run`], so the process
///   is killed with its process group when the job is to stop, and also when
///   the handler's future is dropped while the process runs;
/// - races a step that is an API stream through [`CancelScope::until_stopped`];
/// - registers each directory it creates under the temp dir with
///   [`CancelScope::temp_dir`], and each file with [`CancelScope::temp_file`],
///   which [`CancelScope::cleanup`] removes when the job ends, however it
///   ends.
///
/// A pid is registered from its spawn until the wait that reaps it has
/// returned, so a kill does not reach a pid the kernel has handed out again,
/// bar the instant between that reap and the pid's removal.
#[derive(Debug)]
pub struct CancelScope {
    stopped: AtomicBool,
    stop_signal: Notify,
    processes: Mutex<Vec<u32>>,
    temp_dirs: Mutex<Vec<PathBuf>>,
    temp_files: Mutex<Vec<PathBuf>>,
}

impl Default for CancelScope {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelScope {
    /// A scope for a job nobody has asked to stop.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stopped: AtomicBool::new(false),
            stop_signal: Notify::new(),
            processes: Mutex::new(Vec::new()),
            temp_dirs: Mutex::new(Vec::new()),
            temp_files: Mutex::new(Vec::new()),
        }
    }

    /// Ask the job to stop, and kill every process it started through this
    /// scope.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.stop_signal.notify_waiters();
        for pid in locked(&self.processes).iter() {
            kill_group(*pid);
        }
    }

    /// Has the job been asked to stop?
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Ends once the job has been asked to stop.
    pub async fn stopped(&self) {
        loop {
            let notified = self.stop_signal.notified();
            if self.is_stopped() {
                return;
            }
            notified.await;
        }
    }

    /// [`JobError::Cancelled`] once the job is to stop, and nothing before.
    pub fn check(&self) -> JobResult<()> {
        if self.is_stopped() { Err(JobError::Cancelled) } else { Ok(()) }
    }

    /// Run `work` to the end, or end it with [`JobError::Cancelled`] when the
    /// job is asked to stop first.
    ///
    /// `work` is dropped where it stands, so it must be safe to drop: a stream
    /// read from Docker's API, whose drop closes the request, or a wait on a
    /// task that is harmless to leave running. It must not be a step that
    /// changes what is running.
    pub async fn until_stopped<T>(&self, work: impl Future<Output = JobResult<T>>) -> JobResult<T> {
        // Dropping `work` is what stops it; see the doc comment.
        // `stopped` only waits, and is run again from its start safely: it
        // re-reads the flag before it waits.
        tokio::select! {
            result = work => result,
            () = self.stopped() => Err(JobError::Cancelled),
        }
    }

    /// Run `command` to the end and return what it wrote, or
    /// [`JobError::Cancelled`] when the job is asked to stop while it runs.
    pub async fn run(&self, command: &mut Command) -> JobResult<Output> {
        self.spawn(command)?.wait_with_output().await
    }

    /// Start `command` in a process group of its own, killed when the job is
    /// asked to stop.
    ///
    /// # Errors
    ///
    /// [`JobError::Cancelled`] when the job is already to stop, and
    /// [`JobError::Io`] when the command cannot start.
    pub fn spawn(&self, command: &mut Command) -> JobResult<Process<'_>> {
        self.check()?;
        command.process_group(0);
        // The backstop for a `Child` dropped on its own. The process group
        // is what [`Running`] ends.
        command.kill_on_drop(true);
        let child = command.spawn().map_err(JobError::Io)?;
        let Some(pid) = child.id() else {
            return Err(JobError::Other("the process started without an id".to_owned()));
        };
        locked(&self.processes).push(pid);
        let running = Running { scope: self, pid, armed: true };
        // Asked to stop between the check and the spawn.
        if self.is_stopped() {
            kill_group(pid);
        }
        debug!(pid, "a job started a process in its own process group");
        Ok(Process { child, running })
    }

    /// A directory the job created under the temp dir. [`Self::cleanup`]
    /// removes it when the job ends, however it ends.
    pub fn temp_dir(&self, path: PathBuf) {
        locked(&self.temp_dirs).push(path);
    }

    /// A file the job created under the temp dir, such as a private key it
    /// writes for one step. [`Self::cleanup`] removes it when the job ends,
    /// however it ends.
    pub fn temp_file(&self, path: PathBuf) {
        locked(&self.temp_files).push(path);
    }

    /// Remove the registered directories and files, whether the job was
    /// asked to stop or not.
    ///
    /// The worker calls it once the handler's future has ended: the job is
    /// `done`, `failed`, `cancelled`, or let go to run again. By then what
    /// the job started through this scope has ended with the handler, so
    /// nothing writes in those directories any more.
    ///
    /// Calling it twice removes nothing the second time.
    pub async fn cleanup(&self) {
        let dirs = std::mem::take(&mut *locked(&self.temp_dirs));
        for dir in dirs {
            if let Err(e) = tokio::fs::remove_dir_all(&dir).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                warn!(dir = %dir.display(), error = %e, "could not remove a temp directory of an ended job");
            }
        }
        let files = std::mem::take(&mut *locked(&self.temp_files));
        for file in files {
            if let Err(e) = tokio::fs::remove_file(&file).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                warn!(file = %file.display(), error = %e, "could not remove a temp file of an ended job");
            }
        }
    }
}

/// A process started through a [`CancelScope`], not yet waited for.
#[derive(Debug)]
pub struct Process<'a> {
    child: Child,
    running: Running<'a>,
}

impl Process<'_> {
    /// The child itself, to reach its pipes.
    pub fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    /// Wait for the process, and return what it wrote.
    ///
    /// # Errors
    ///
    /// [`JobError::Cancelled`] when the job was asked to stop, and
    /// [`JobError::Io`] when the wait fails.
    pub async fn wait_with_output(mut self) -> JobResult<Output> {
        let output = self.child.wait_with_output().await.map_err(JobError::Io)?;
        self.running.finish();
        self.running.scope.check()?;
        Ok(output)
    }
}

/// Cancel the older deployments of an application that a new one replaces
/// (JOB-008).
///
/// Which ones is the application's `cancel_superseded` setting. `never`
/// cancels nothing. `queued_only` cancels the ones still waiting.
/// `queued_and_running` also asks a running one to stop, which ends it while
/// it is preparing and lets it finish if it is already replacing the service.
///
/// The scope is one line of deployment: the application's production
/// deployments (`preview_deployment_id` left empty), or the deployments of
/// that preview deployment.
///
/// Call it before the new job is enqueued, so that the new job is never among
/// the ones it cancels. Two deploys requested at the same instant can then
/// both survive, each enqueued after the other's pass; they run in order.
///
/// # Errors
///
/// Returns the error of a read or of a move that did not come from a job
/// finishing or being claimed first.
#[instrument(skip_all, fields(application_id, preview_deployment_id))]
pub async fn supersede<C: ConnectionTrait>(
    db: &C,
    application_id: &str,
    preview_deployment_id: Option<&str>,
    mode: CancelSuperseded,
) -> Result<Cancelled, QueueError> {
    if mode == CancelSuperseded::Never {
        return Ok(Cancelled::default());
    }
    let statuses: &[JobStatus] = if mode == CancelSuperseded::QueuedAndRunning {
        &[JobStatus::Queued, JobStatus::Running]
    } else {
        &[JobStatus::Queued]
    };
    let preview = preview_deployment_id.map_or(PreviewScope::Production, PreviewScope::Preview);
    let older = JobFilter {
        application_id: Some(application_id),
        preview,
        kinds: &[JobKind::Deploy],
        statuses,
        ..Default::default()
    };
    let jobs = queue::list_jobs(db, older).await?;
    let cancelled = queue::cancel_jobs(db, jobs).await?;
    debug!(
        queued = cancelled.cancelled.len(),
        running = cancelled.stopping.len(),
        "cancelled the deployments a new one supersedes"
    );
    Ok(cancelled)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]
mod tests {
    use oxploy_infra::db::entities::enums::{CancelSuperseded, JobKind, JobStatus};
    use oxploy_test_support::db::create_test_db;
    use oxploy_test_support::skip_without_database;
    use serde_json::json;

    use super::supersede;
    use crate::queue::{Actor, NewJob};

    /// A deploy job of `app_id` naming `deployment_id`.
    fn deploy_job(app_id: &str, deployment_id: &str) -> NewJob {
        NewJob::new(
            JobKind::Deploy,
            json!({ "application_id": app_id, "deployment_id": deployment_id, "app_name": "app" }),
            None,
            Actor::System,
        )
        .unwrap()
    }

    async fn status(db: &sea_orm::DatabaseConnection, id: &str) -> JobStatus {
        crate::queue::find_job(db, id).await.unwrap().expect("the job").status
    }

    /// P02.S05 (JOB-008): superseding honours the per-application mode.
    #[tokio::test]
    async fn supersede_honours_never_queued_only_and_queued_and_running() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let running = crate::queue::enqueue(&db, deploy_job("app-1", "d-1")).await.unwrap();
        let queued = crate::queue::enqueue(&db, deploy_job("app-1", "d-2")).await.unwrap();
        let other_app = crate::queue::enqueue(&db, deploy_job("app-2", "d-3")).await.unwrap();
        let claimed = crate::queue::claim(&db, "worker-a").await.unwrap().expect("claimed");
        assert_eq!(claimed.id, running.id);

        // Never: nothing is cancelled.
        let out = supersede(&db, "app-1", None, CancelSuperseded::Never).await.unwrap();
        assert!(out.cancelled.is_empty() && out.stopping.is_empty());
        assert_eq!(status(&db, &queued.id).await, JobStatus::Queued);

        // QueuedOnly: the waiting one ends cancelled, the running one is left.
        let out = supersede(&db, "app-1", None, CancelSuperseded::QueuedOnly).await.unwrap();
        assert_eq!(out.cancelled.len(), 1);
        assert!(out.stopping.is_empty());
        assert_eq!(status(&db, &queued.id).await, JobStatus::Cancelled);
        assert_eq!(status(&db, &running.id).await, JobStatus::Running);

        // A fresh queued one, then QueuedAndRunning asks both to stop.
        let queued2 = crate::queue::enqueue(&db, deploy_job("app-1", "d-4")).await.unwrap();
        let out = supersede(&db, "app-1", None, CancelSuperseded::QueuedAndRunning).await.unwrap();
        assert_eq!(status(&db, &queued2.id).await, JobStatus::Cancelled);
        assert_eq!(status(&db, &running.id).await, JobStatus::CancelRequested);
        assert_eq!(out.stopping.len(), 1);

        // Another application's job is never touched.
        assert_eq!(status(&db, &other_app.id).await, JobStatus::Queued);
    }
}
