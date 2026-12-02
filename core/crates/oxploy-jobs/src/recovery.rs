//! Crash recovery: what becomes of the work a stopped server left behind
//! (P02.S06).
//!
//! A worker refreshes `heartbeat_at` of the job it runs every
//! [`HEARTBEAT_INTERVAL`](crate::queue::HEARTBEAT_INTERVAL). A held job whose
//! heartbeat is older than [`STALE_AFTER`] has no live worker: the process died,
//! or lost the database. [`recover_stale`] finds those jobs, moves each through
//! `interrupted`, and then on to what its kind allows:
//!
//! - a kind that can run again without harm ([`runs_again`]): a deploy, a
//!   compose deploy, a database deployment or a cleanup. It goes back on the
//!   queue, once. When its worker dies a second time, it fails instead;
//! - a backup or a restore cannot run again safely: halfway through, it may
//!   have replaced what it was writing to. It fails with a reason, and
//!   [`notify_failed`] tells the channels subscribed to backups of its kind.
//!
//! [`recover_stale`] runs at boot, and then in the worker pool's sweeper every
//! [`SWEEP_INTERVAL`]. A server restarted inside [`STALE_AFTER`] of its crash
//! finds heartbeats still young, and the sweeper takes the jobs as they go
//! stale.
//!
//! [`at_boot`] also ends the `deployment` rows that were left `running` and
//! that no job names. Nothing can resume them: the server stopped before their
//! job was put on the queue, or they were work that runs off the queue, such as
//! a scheduled command.
//!
//! [`remove_unheld_clones`] runs in each sweep after [`recover_stale`]. A
//! worker that died removes nothing, so the clone of its deploy stays under the
//! temp dir until the job's end is read there: once no job that names the
//! deployment is held, the clone goes (JOB-026).

use std::path::{Path, PathBuf};
use std::time::Duration;

use oxploy_infra::db::entities::enums::{DeploymentStatus, JobKind, JobStatus};
use oxploy_infra::db::entities::{deployment, job};
use oxploy_notifications::{NotificationEvent, NotificationMessage, Severity};
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::sea_query::{Condition, Expr, LockType};
use sea_orm::{
    ActiveEnum, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, TransactionTrait,
};
use time::OffsetDateTime;
use tracing::{error, info, instrument, warn};

use crate::deploy::BUILD_DIR_PREFIX;
use crate::queue::{self, Holder, QueueError};

/// How old the heartbeat of a held job must be for its worker to count as
/// gone: three missed heartbeats.
pub const STALE_AFTER: Duration = Duration::from_secs(3 * queue::HEARTBEAT_INTERVAL.as_secs());

/// How often the sweeper looks for the jobs of dead workers.
pub const SWEEP_INTERVAL: Duration = queue::HEARTBEAT_INTERVAL;

/// The reason written on a job when its worker is found gone.
const INTERRUPTED: &str = "interrupted: the worker that ran it stopped";

/// The reason on a `deployment` row that no job names.
const NEVER_RESUMED: &str =
    "the server stopped before this deployment ended, and nothing resumes it: start it again";

/// Can a job of this kind run again after its worker died?
#[must_use]
pub const fn runs_again(kind: JobKind) -> bool {
    matches!(
        kind,
        JobKind::Deploy | JobKind::ComposeDeploy | JobKind::DatabaseDeploy | JobKind::Cleanup
    )
}

/// What one look found and did.
#[derive(Debug, Default)]
pub struct Recovered {
    /// The jobs that went back on the queue, to run once more.
    pub requeued: Vec<job::Model>,
    /// The jobs that failed: a backup or a restore, or a job whose worker died
    /// a second time.
    pub failed: Vec<job::Model>,
}

/// What the server found at boot, and what it did with it.
#[derive(Debug, Default)]
pub struct Found {
    /// What became of the jobs whose worker had stopped.
    pub jobs: Recovered,
    /// The `deployment` rows that were `running`, that no job names, and that
    /// are now `cancelled`.
    pub never_resumed: u64,
}

/// A held job whose heartbeat is missing or older than [`STALE_AFTER`]. The
/// database compares the timestamps, because it wrote the heartbeat.
fn stale() -> Condition {
    let too_old = Expr::cust(format!(
        "CURRENT_TIMESTAMP - INTERVAL '{secs} seconds'",
        secs = STALE_AFTER.as_secs()
    ));
    Condition::any()
        .add(job::Column::HeartbeatAt.is_null())
        .add(Expr::col(job::Column::HeartbeatAt).lt(too_old))
}

/// Why a job that cannot run again failed.
fn reason(failed: &job::Model) -> String {
    if runs_again(failed.kind) {
        return format!(
            "interrupted twice: the worker that ran it stopped again on run {}, so it was not \
             started a third time",
            failed.attempt
        );
    }
    let kind = failed.kind.as_str();
    format!(
        "interrupted: the server stopped while this {kind} ran. It was not started again, because \
         a {kind} that ran halfway cannot safely run twice"
    )
}

/// Find the jobs whose worker stopped, and take each to what its kind allows.
///
/// Each job is judged again under its row lock, so a worker that was only slow
/// to write its heartbeat keeps its job. It is moved with
/// [`queue::transition`], twice, in one transaction: to `interrupted`, then
/// back to `queued`, or on to `failed` with its [`reason`]. A linked
/// `deployment` row follows the second move: one whose job failed reads `error`
/// with the reason, and one whose job went back stays as it was until the job
/// runs again.
///
/// A job that had been asked to stop when its worker died is treated like any
/// other: the request died with the worker, and a job that runs again runs to
/// its end.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a transaction fails, and the
/// error of a move that the job changing state first does not explain.
#[instrument(skip_all)]
pub async fn recover_stale(db: &DatabaseConnection) -> Result<Recovered, QueueError> {
    let held = [JobStatus::Running, JobStatus::CancelRequested];
    let stale_jobs = job::Entity::find()
        .filter(job::Column::Status.is_in(held))
        .filter(stale())
        .order_by_asc(job::Column::CreatedAt)
        .all(db)
        .await?;

    let mut recovered = Recovered::default();
    for stale_job in stale_jobs {
        let tx = db.begin().await?;
        let Some(current) = job::Entity::find_by_id(stale_job.id.clone())
            .filter(job::Column::Status.is_in(held))
            .filter(stale())
            .lock(LockType::Update)
            .one(&tx)
            .await?
        else {
            // It is gone, it is no longer held, or its heartbeat came in first.
            tx.rollback().await?;
            continue;
        };
        queue::transition(
            &tx,
            &current.id,
            current.status,
            JobStatus::Interrupted,
            Holder::Anyone,
            Some(INTERRUPTED),
        )
        .await?;
        let again = runs_again(current.kind) && current.attempt <= 1;
        let (end, why) = if again {
            (JobStatus::Queued, None)
        } else {
            (JobStatus::Failed, Some(reason(&current)))
        };
        let row = queue::transition(
            &tx,
            &current.id,
            JobStatus::Interrupted,
            end,
            Holder::Anyone,
            why.as_deref(),
        )
        .await?;
        tx.commit().await?;

        if again {
            info!(
                job_id = %row.id,
                kind = %row.kind,
                attempt = row.attempt,
                "the worker of a job stopped; the job is back on the queue"
            );
            recovered.requeued.push(row);
        } else {
            warn!(
                job_id = %row.id,
                kind = %row.kind,
                error = row.error.as_deref().unwrap_or_default(),
                "the worker of a job stopped; the job failed"
            );
            recovered.failed.push(row);
        }
    }
    Ok(recovered)
}

/// Look for the jobs of dead workers once, remove the clones no worker runs,
/// and tell of the backups and the restores that failed.
///
/// # Errors
///
/// Returns the error of [`recover_stale`]. The notifications are best-effort,
/// and a look at the clones that fails is logged and made again at the next
/// sweep.
#[instrument(skip_all)]
pub async fn sweep(db: &DatabaseConnection) -> Result<Recovered, QueueError> {
    let recovered = recover_stale(db).await?;
    // After recovery, so that the job of a worker that has just gone stale is
    // read in the state recovery left it.
    if let Err(e) = remove_unheld_clones(db).await {
        error!(error = %e, "the clones of the deploys no worker runs could not be looked for; they are looked for again");
    }
    notify_failed(db, &recovered.failed).await;
    Ok(recovered)
}

/// Remove the clones of the deploys that no worker runs (JOB-026).
///
/// Each directory under the temp dir whose name is [`BUILD_DIR_PREFIX`] followed
/// by a deployment id is the clone of one application deploy, which the worker
/// that ran it removes when the job ends under it
/// ([`CancelScope::cleanup`](crate::cancel::CancelScope::cleanup)).
/// A worker that died removes nothing, and only a new run of its job cleared
/// the directory. So, for each clone, the jobs whose payload names that
/// deployment are read under their row locks, and the directory is removed
/// when none is held: the job ended without another run, is waiting for one,
/// or no longer exists. A job that runs again clears the directory before it
/// clones, so it loses nothing it needed.
///
/// The lock keeps this from taking a clone from under a worker. A claim takes
/// `FOR UPDATE SKIP LOCKED` on the row it moves to `running`
/// ([`queue::claim`]), so it steps over a row held here and comes back once the
/// directory is gone; and a claim that holds the row when this look comes is
/// waited for, and its job is then read as held. Without the lock, a worker
/// could claim a requeued job, make its clone, and lose it to this look a
/// moment later.
///
/// A directory that cannot be removed is logged, and looked at again.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a transaction fails. A temp
/// dir that cannot be read is logged, and nothing is removed.
#[instrument(skip_all)]
pub async fn remove_unheld_clones(db: &DatabaseConnection) -> Result<(), QueueError> {
    for (deployment_id, dir) in clone_dirs().await {
        let tx = db.begin().await?;
        // Every state, under the lock: a claim in flight is waited for here.
        let jobs = job::Entity::find()
            .filter(
                Expr::col(job::Column::Payload)
                    .cast_json_field("deployment_id")
                    .eq(deployment_id.as_str()),
            )
            .order_by_asc(job::Column::Id)
            .lock(LockType::Update)
            .all(&tx)
            .await?;
        if jobs.iter().any(|job| queue::is_held(job.status)) {
            tx.commit().await?;
            continue;
        }
        remove_clone(&dir).await;
        tx.commit().await?;
    }
    Ok(())
}

/// The clone directories under the temp dir, each with the deployment id its
/// name carries after [`BUILD_DIR_PREFIX`].
///
/// Only a directory counts: a symlink of that name was not made by a deploy,
/// and is left alone.
async fn clone_dirs() -> Vec<(String, PathBuf)> {
    let temp = std::env::temp_dir();
    let mut found = Vec::new();
    let mut entries = match tokio::fs::read_dir(&temp).await {
        Ok(entries) => entries,
        Err(e) => {
            warn!(dir = %temp.display(), error = %e, "the temp dir could not be read for the clones of ended deploys");
            return found;
        }
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(e) => {
                warn!(dir = %temp.display(), error = %e, "the temp dir could not be read to its end for the clones of ended deploys");
                break;
            }
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(deployment_id) = name.strip_prefix(BUILD_DIR_PREFIX).filter(|id| !id.is_empty())
        else {
            continue;
        };
        if entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
            found.push((deployment_id.to_owned(), entry.path()));
        }
    }
    found
}

/// Remove one clone, and say so. One that is gone already is not an error.
async fn remove_clone(dir: &Path) {
    match tokio::fs::remove_dir_all(dir).await {
        Ok(()) => {
            info!(dir = %dir.display(), "the clone of a deploy no worker runs was removed");
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            warn!(dir = %dir.display(), error = %e, "the clone of a deploy no worker runs could not be removed; it is removed at the next look");
        }
    }
}

/// Tell the channels subscribed to backups of each failed job's kind that it
/// did not finish.
///
/// There is no event for a failed backup or restore yet (NTF-011, in
/// `docs/plans/13-notifications.md`), so the message goes under the event of a
/// completed backup of the same kind. A failed deploy is not told here: its
/// deployment carries the reason.
pub async fn notify_failed(db: &DatabaseConnection, failed: &[job::Model]) {
    for failed_job in failed.iter().filter(|job| !runs_again(job.kind)) {
        let Some((event, message)) = failure_notice(failed_job) else {
            continue;
        };
        crate::notify_event(db, event, message).await;
    }
}

/// The event, and the message, that tell of one failed backup or restore.
fn failure_notice(failed: &job::Model) -> Option<(NotificationEvent, NotificationMessage)> {
    let payload_text = |key: &str| {
        failed
            .payload
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
    };
    let (event, what) = match failed.kind {
        JobKind::Backup => {
            let event = match payload_text("backup_type").unwrap_or_default() {
                "compose" => NotificationEvent::VolumeBackup,
                "web-server" => NotificationEvent::ServerBackup,
                _ => NotificationEvent::DatabaseBackup,
            };
            (event, "backup")
        }
        JobKind::Restore => (NotificationEvent::DatabaseBackup, "database restore"),
        JobKind::VolumeRestore => (NotificationEvent::VolumeBackup, "volume restore"),
        JobKind::WebServerRestore => (NotificationEvent::ServerBackup, "web server restore"),
        JobKind::Deploy | JobKind::ComposeDeploy | JobKind::DatabaseDeploy | JobKind::Cleanup => {
            return None;
        }
    };
    let name = payload_text("app_name").or_else(|| payload_text("backup_id")).unwrap_or("unknown");
    let message = NotificationMessage::new(
        format!("Interrupted {what}"),
        format!(
            "The {what} of \"{name}\" did not finish. {} Start it again yourself. Job {}.",
            failed.error.as_deref().unwrap_or_default(),
            failed.id
        ),
    )
    .severity(Severity::Error)
    .field("event", event.as_str().to_owned())
    .field("job", failed.id.clone());
    Some((event, message))
}

/// Cancel every `deployment` row that is `running` and that no job names.
///
/// A deployment is named by the job that carries its id. One whose job exists
/// is left alone, whatever the job's state: the job moves it. One that no job
/// names has nothing left that can end it, so it is marked `cancelled` with
/// [`NEVER_RESUMED`] as its reason.
///
/// This runs before the server accepts a request, so it cannot meet a
/// deployment whose job is being queued.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a write fails.
#[instrument(skip_all)]
pub async fn cancel_never_resumed(db: &DatabaseConnection) -> Result<u64, QueueError> {
    let running = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
        .all(db)
        .await?;
    let mut cancelled = 0;
    for row in &running {
        let named_by_a_job = job::Entity::find()
            .filter(
                Expr::col(job::Column::Payload)
                    .cast_json_field("deployment_id")
                    .eq(&row.deployment_id),
            )
            .count(db)
            .await?
            > 0;
        if named_by_a_job {
            continue;
        }
        let now = OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        deployment::Entity::update_many()
            .col_expr(deployment::Column::Status, DeploymentStatus::Cancelled.as_enum())
            .col_expr(deployment::Column::FinishedAt, Expr::value(Some(now)))
            .col_expr(deployment::Column::ErrorMessage, Expr::value(Some(NEVER_RESUMED.to_owned())))
            .filter(deployment::Column::DeploymentId.eq(&row.deployment_id))
            .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
            .exec(db)
            .await?;
        info!(
            deployment_id = %row.deployment_id,
            title = %row.title,
            "a deployment that no job names was cancelled"
        );
        cancelled += 1;
    }
    Ok(cancelled)
}

/// What the server found when it started, and what it did with it: the jobs
/// whose worker stopped, and the deployments that nothing can resume.
///
/// # Errors
///
/// Returns the error of [`recover_stale`] or of [`cancel_never_resumed`].
#[instrument(skip_all)]
pub async fn at_boot(db: &DatabaseConnection) -> Result<Found, QueueError> {
    let jobs = recover_stale(db).await?;
    let never_resumed = cancel_never_resumed(db).await?;
    Ok(Found { jobs, never_resumed })
}
