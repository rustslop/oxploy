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
//! A cloud instance that a builder started for a run is terminated by
//! [`crate::cloud_builder::terminate_leftovers`], at boot and in each sweep.
//! The run that asked for it stopped with the server, or with its worker, and
//! nothing else ends it.
//!
//! [`remove_unheld_clones`] runs in each sweep after [`recover_stale`]. A
//! worker that died removes nothing, so what its deploy left under the temp
//! dir stays there until the job's end is read there: once no job that names
//! the deployment is held, its clone goes (JOB-026), and so go the file its
//! private git key was written to, the directory of its registry login
//! (JOB-029), and the directory of its Railpack plan.
//!
//! [`remove_staged_imports`] runs in the same sweep, for the same reason: the
//! dump an import staged under the data directory goes once the jobs that
//! name it have all ended, so a dump of up to 10 GiB does not stay because its
//! import was cancelled from the queue or lost its worker (DBS-037). A dump
//! that no job names goes once it has gone an hour without being written to:
//! that is an upload whose request died before its job was queued (DBS-040).
//!
//! [`let_go_of_unheld_volumes`] runs in the same sweep and at boot, for the
//! runs of volume backups that stopped what uses their volume (P08.S08). Such
//! a run keeps a row in `volume_backup_hold`, written before each stop, and
//! starts again everything itself on every path of its own; when its worker
//! dies mid-copy the row is what is left, and it is read to start again what
//! the run stopped, once no worker holds the run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use oxploy_infra::db::entities::enums::{DeploymentStatus, JobKind, JobStatus};
use oxploy_infra::db::entities::{
    deployment, deployment_screenshot, image_scan, job, server, volume_backup_hold,
};
use oxploy_infra::server::ServerContext;
use oxploy_notifications::{NotificationEvent, NotificationMessage, Severity};
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::sea_query::{Condition, Expr, LockType};
use sea_orm::{
    ActiveEnum, ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set,
    TransactionTrait,
};
use time::OffsetDateTime;
use tracing::{error, info, instrument, warn};

use crate::backup::Stopped;
use crate::deploy::{
    BUILD_DIR_PREFIX, DOCKERFILE_DIR_PREFIX, GIT_KEY_FILE_PREFIX, RAILPACK_DIR_PREFIX,
    REGISTRY_DIR_PREFIX,
};
use crate::queue::{self, Holder, QueueError};
use crate::{JobError, JobResult};

/// How old the heartbeat of a held job must be for its worker to count as
/// gone: three missed heartbeats.
pub const STALE_AFTER: Duration = Duration::from_secs(3 * queue::HEARTBEAT_INTERVAL.as_secs());

/// How often the sweeper looks for the jobs of dead workers.
pub const SWEEP_INTERVAL: Duration = queue::HEARTBEAT_INTERVAL;

/// How long a staged dump that no job names must go without being written to
/// for the request that staged it to count as gone (DBS-040): an hour.
///
/// Nothing writes to such a file but the request that streams the upload, and
/// that request is gone for good when the server stopped under it or let go
/// of it. An hour, so that an upload whose connection stalls and comes back
/// still finds its file: a shorter wait would take it from under a request
/// that is only slow to be sent the rest of its dump.
pub const STAGED_STALE_AFTER: Duration = Duration::from_hours(1);

/// The reason written on a job when its worker is found gone.
const INTERRUPTED: &str = "interrupted: the worker that ran it stopped";

/// The reason on a `deployment` row that no job names.
const NEVER_RESUMED: &str =
    "the server stopped before this deployment ended, and nothing resumes it: start it again";

/// What became of the row of one run of a volume backup that no worker holds
/// ([`let_go_of_unheld_volumes`]).
enum Released {
    /// A worker holds the run: it is left alone, and its worker starts again
    /// what it stopped.
    Held,
    /// Everything it named is started again, and the row is gone.
    LetGo,
    /// The server it names is gone: nothing could be started again from here,
    /// and the row is gone too.
    Gone,
    /// Some of what it named could not be started again, and the row keeps it.
    Left(Vec<String>),
}

/// Can a job of this kind run again after its worker died?
///
/// An upgrade of the proxy image can: it first brings back the container a
/// run that did not finish left aside, so the proxy is never left without
/// its container. A reconcile of the routes can: it writes the same files
/// again from the rows, so a second run ends where the first would have. A
/// server made at a cloud provider can: the row of the server says which one
/// the provider made, so the run goes on from there instead of asking again.
#[must_use]
pub const fn runs_again(kind: JobKind) -> bool {
    matches!(
        kind,
        JobKind::Deploy
            | JobKind::ComposeDeploy
            | JobKind::DatabaseDeploy
            | JobKind::Cleanup
            | JobKind::Build
            | JobKind::ProxyUpgrade
            | JobKind::ProxyReconcile
            | JobKind::CloudProvision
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
    /// The cloud instances that a builder started for runs which no worker
    /// holds, and that are now terminated.
    pub cloud_instances_terminated: usize,
    /// The runs of volume backups that no worker held, and whose stopped
    /// containers and Swarm services are all started again.
    pub volumes_let_go: usize,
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

/// Look once for the jobs of dead workers and for what they left behind.
///
/// The volume backups that no worker runs stopped are started again, what the
/// deploys no worker runs left under the temp dir and the staged dumps nothing
/// will read is removed, and the backups and the restores that failed are told
/// of.
///
/// `data_dir` is the data directory of this server, under which an import
/// stages its upload.
///
/// # Errors
///
/// Returns the error of [`recover_stale`]. The notifications are best-effort,
/// and a look at what the deploys left or at the staged dumps that fails is
/// logged and made again at the next sweep.
#[instrument(skip_all)]
pub async fn sweep(db: &DatabaseConnection, data_dir: &str) -> Result<Recovered, QueueError> {
    let recovered = recover_stale(db).await?;
    // After recovery, so that the run of a worker that has just gone stale is
    // read as no longer held, and what it stopped is started again now.
    // Boxed: it reaches servers over SSH, and that future is larger than the
    // callers of this one may hold on their stack.
    if let Err(e) = Box::pin(let_go_of_unheld_volumes(db)).await {
        error!(error = %e, "what the volume backups no worker runs stopped could not be looked for; it is looked for again");
    }
    if let Err(e) = remove_unheld_clones(db).await {
        error!(error = %e, "what the deploys no worker runs left under the temp dir could not be looked for; it is looked for again");
    }
    if let Err(e) = remove_staged_imports(db, data_dir).await {
        error!(error = %e, "the staged dumps that nothing will read could not be looked for; they are looked for again");
    }
    crate::transfer::recover_interrupted_transfers(db, &recovered.failed).await;
    // After recovery, so that the job of a worker that has just gone stale
    // is read as no longer held, and its cloud instance is ended.
    if let Err(e) = crate::cloud_builder::terminate_leftovers(db).await {
        error!(error = %e, "the cloud instances that no run holds could not all be looked for; it is looked for again");
    }
    notify_failed(db, &recovered.failed).await;
    Ok(recovered)
}

/// Start again what the runs of volume backups that no worker holds stopped
/// (P08.S08, BAK-028), and say how many are all started again.
///
/// A run of a volume backup that stops what uses the volume while it is copied
/// keeps a row in `volume_backup_hold`: written before each stop, and changed
/// as each is started again ([`backup::Stopped`](crate::backup::Stopped)). The
/// run starts again everything on every path of its own. When its worker dies
/// mid-copy the row is what is left, and nothing else would ever start the
/// containers again or scale the Swarm services back. So each row is read with
/// the row of its run locked, as a claim locks it: when no worker holds the
/// run, because it failed when its worker was found gone, was let go of at a
/// shutdown and not claimed again yet, or is gone altogether, what the row
/// names is started again on the server it names, and the row goes when all of
/// it was.
///
/// A run that is held is left alone: its worker starts again what it stopped
/// itself. The lock keeps a run that is just being claimed from being read as
/// unheld, so what its new attempt stops is never started under its copy. A
/// server that cannot be reached is logged, and tried again at the next sweep.
/// Each line said goes to the log of the run's deployment.
///
/// # Errors
///
/// Returns [`QueueError::Database`] when the rows cannot be read. A run that
/// could not be let go of is logged, and looked at again.
#[instrument(skip_all)]
pub async fn let_go_of_unheld_volumes(db: &DatabaseConnection) -> Result<usize, QueueError> {
    let holds = volume_backup_hold::Entity::find()
        .order_by_asc(volume_backup_hold::Column::HeldAt)
        .all(db)
        .await?;
    let mut let_go = 0;
    for hold in holds {
        match let_go_of_one(db, &hold).await {
            Ok(Released::LetGo) => let_go += 1,
            Ok(Released::Held | Released::Gone) => {}
            Ok(Released::Left(failed)) => warn!(
                job_id = %hold.job_id,
                failed = %failed.join("; "),
                "what a volume backup that no worker runs stopped could not all be started again; it is tried again at the next sweep"
            ),
            Err(e) => warn!(
                job_id = %hold.job_id,
                error = %e,
                "what a volume backup that no worker runs stopped could not be started again; it is tried again at the next sweep"
            ),
        }
    }
    Ok(let_go)
}

/// Whether a worker holds the run `job_id`. A run that no longer exists is
/// held by nobody.
///
/// The row is taken `FOR UPDATE`: on the connection of an open transaction the
/// lock stays until it ends, and a claim, which locks the row it takes, is
/// waited for here and then read as holding the run.
async fn run_is_held<C: ConnectionTrait>(db: &C, job_id: &str) -> Result<bool, sea_orm::DbErr> {
    Ok(job::Entity::find_by_id(job_id.to_owned())
        .lock(LockType::Update)
        .one(db)
        .await?
        .is_some_and(|job| queue::is_held(job.status)))
}

/// What one row names, ready to be started again: the server it is on, what it
/// names, and the log of its run.
struct ToStart {
    server: ServerContext,
    stopped: Stopped,
    log_path: String,
}

/// [`let_go_of_unheld_volumes`] for one row.
///
/// The server is reached before anything is locked: reaching it can take a
/// while, and a run a worker holds must not make the sweeper wait for it.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a row cannot be read or written, and
/// the error of [`ServerContext::resolve`] when the server cannot be reached.
/// Nothing is started again then, and the row is left as it was.
async fn let_go_of_one(
    db: &DatabaseConnection,
    hold: &volume_backup_hold::Model,
) -> JobResult<Released> {
    // Read once without holding anything: a run a worker holds is left alone.
    if run_is_held(db, &hold.job_id).await? {
        return Ok(Released::Held);
    }
    let Some(ToStart { server, stopped, log_path }) = what_to_start(db, hold).await? else {
        return Ok(Released::Gone);
    };
    let log = crate::backup::Log::new(&log_path);

    let tx = db.begin().await?;
    // Read again under the lock: a worker that claimed the run in between is
    // waited for, and read as holding it, so what its new attempt stops is
    // never started under its copy.
    if run_is_held(&tx, &hold.job_id).await? {
        tx.rollback().await?;
        return Ok(Released::Held);
    }
    let released = start_again_and_record(&tx, hold, server, stopped, &log).await;
    match &released {
        // The row could not be written: what it had still names everything
        // that is stopped, so nothing is lost by trying again.
        Err(_) => tx.rollback().await?,
        Ok(_) => tx.commit().await?,
    }
    released
}

/// Reach the server of `hold` and read what it names, or take the row away
/// when its server is gone: nothing could be started again from here.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a row cannot be read or the row cannot
/// be taken away, the error of [`ServerContext::resolve`] when the server
/// cannot be reached, and [`JobError::Other`] when what the row keeps cannot
/// be read back.
async fn what_to_start(
    db: &DatabaseConnection,
    hold: &volume_backup_hold::Model,
) -> JobResult<Option<ToStart>> {
    let job = job::Entity::find_by_id(hold.job_id.clone()).one(db).await?;
    let log_path = job
        .as_ref()
        .and_then(|job| job.payload.get("log_path"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let remote =
        hold.server_id.as_deref().filter(|id| !oxploy_infra::server::is_local_server_id(Some(id)));
    if let Some(id) = remote
        && server::Entity::find_by_id(id.to_owned()).one(db).await?.is_none()
    {
        warn!(
            job_id = %hold.job_id,
            server_id = %id,
            "the server a volume backup that no worker runs stopped things on is gone; what it \
             stopped cannot be started again from here"
        );
        volume_backup_hold::Entity::delete_by_id(hold.job_id.clone()).exec(db).await?;
        return Ok(None);
    }
    let server = ServerContext::resolve(db, hold.server_id.as_deref()).await?;
    let stopped = crate::backup::from_stopped(hold.stopped.clone())?;
    Ok(Some(ToStart { server, stopped, log_path }))
}

/// Start again what `stopped` names on `server`, and bring the row of `hold`
/// up to date or take it away.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the row cannot be written, and
/// [`JobError::Other`] when what is left cannot be written.
async fn start_again_and_record(
    tx: &DatabaseTransaction,
    hold: &volume_backup_hold::Model,
    server: ServerContext,
    mut stopped: Stopped,
    log: &crate::backup::Log<'_>,
) -> JobResult<Released> {
    if stopped.is_empty() {
        volume_backup_hold::Entity::delete_by_id(hold.job_id.clone()).exec(tx).await?;
        return Ok(Released::LetGo);
    }
    log.say(
        "The worker that ran this volume backup is gone; starting again what the backup stopped",
    )
    .await;
    let failed = crate::backup::start_again(server.docker(), &mut stopped, log).await;
    if stopped.is_empty() {
        volume_backup_hold::Entity::delete_by_id(hold.job_id.clone()).exec(tx).await?;
    } else {
        let left = serde_json::to_value(&stopped).map_err(|e| {
            JobError::Other(format!(
                "what a run of a volume backup stopped could not be written: {e}"
            ))
        })?;
        volume_backup_hold::Entity::update_many()
            .col_expr(volume_backup_hold::Column::Stopped, Expr::value(left))
            .filter(volume_backup_hold::Column::JobId.eq(hold.job_id.as_str()))
            .exec(tx)
            .await?;
    }
    if failed.is_empty() { Ok(Released::LetGo) } else { Ok(Released::Left(failed)) }
}

/// Remove what the deploys that no worker runs left under the temp dir
/// (JOB-026, JOB-029).
///
/// Each entry under the temp dir whose name is [`BUILD_DIR_PREFIX`],
/// [`GIT_KEY_FILE_PREFIX`], [`REGISTRY_DIR_PREFIX`] or
/// [`RAILPACK_DIR_PREFIX`] followed by a deployment id was made by the deploy
/// of that id: the clone of its repository, the file its private git key was
/// written to, the directory of its registry login, and the directory of its
/// Railpack plan. The worker that ran it removes each when the job ends under it
/// ([`CancelScope::cleanup`](crate::cancel::CancelScope::cleanup)). A worker
/// that died removes nothing, and only a new run of its job cleared what it
/// found. So, for each deployment, the jobs whose payload names it are read
/// under their row locks, and what it left is removed when none is held: the
/// job ended without another run, is waiting for one, or no longer exists. A
/// job that runs again clears what it finds before it makes its own, so it
/// loses nothing it needed.
///
/// The lock keeps this from taking anything from under a worker. A claim takes
/// `FOR UPDATE SKIP LOCKED` on the row it moves to `running`
/// ([`queue::claim`]), so it steps over a row held here and comes back once
/// the entry is gone; and a claim that holds the row when this look comes is
/// waited for, and its job is then read as held. Without the lock, a worker
/// could claim a requeued job, make its clone, and lose it to this look a
/// moment later.
///
/// Something that cannot be removed is logged, and looked at again.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a transaction fails. A temp
/// dir that cannot be read is logged, and nothing is removed.
#[instrument(skip_all)]
pub async fn remove_unheld_clones(db: &DatabaseConnection) -> Result<(), QueueError> {
    for (deployment_id, left) in leftovers().await {
        let tx = db.begin().await?;
        // Every state, under the lock: a claim in flight is waited for here.
        // The run of a build resource names nothing after its own id, so the
        // job of that id is read too.
        let jobs = job::Entity::find()
            .filter(
                Condition::any()
                    .add(
                        Expr::col(job::Column::Payload)
                            .cast_json_field("deployment_id")
                            .eq(deployment_id.as_str()),
                    )
                    .add(Expr::col(job::Column::Id).eq(deployment_id.as_str())),
            )
            .order_by_asc(job::Column::Id)
            .lock(LockType::Update)
            .all(&tx)
            .await?;
        if jobs.iter().any(|job| queue::is_held(job.status)) {
            tx.commit().await?;
            continue;
        }
        if inline_deploy_held(&tx, &deployment_id).await {
            tx.commit().await?;
            continue;
        }
        for (kind, path) in &left {
            kind.remove(path).await;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Whether a deploy that no job of its own names is running inline in a
/// job that started before it: a transfer starts its target workload by
/// running the deploy itself (`start_target_workload`, P05.S09), so the
/// deployment row exists and reads `running` while its clone dirs are
/// in use, but no job payload names it. The outer job still held, and
/// started before the deployment was created, is what holds those dirs
/// until it lets go. A crashed worker's deployment has no such job: its
/// own job ended, and jobs claimed after it was created do not count.
async fn inline_deploy_held(tx: &sea_orm::DatabaseTransaction, deployment_id: &str) -> bool {
    let Ok(Some(deployment)) =
        deployment::Entity::find_by_id(deployment_id.to_owned()).one(tx).await
    else {
        return false;
    };
    if deployment.status != Some(DeploymentStatus::Running) {
        return false;
    }
    let Ok(created_at) = chrono::DateTime::parse_from_rfc3339(&deployment.created_at) else {
        return false;
    };
    let held = job::Entity::find()
        .filter(job::Column::Status.is_in([JobStatus::Running, JobStatus::CancelRequested]))
        .filter(job::Column::StartedAt.lte(created_at))
        .one(tx)
        .await;
    matches!(held, Ok(Some(_)))
}

/// Remove the staged dumps that will never be read (DBS-037, DBS-040).
///
/// A route stages the upload of an import as a file under `imports/` of the
/// data directory, and the job removes it once it has run, however the import
/// went ([`db_import::run_database_import`](crate::db_import::run_database_import)).
/// A job that ends without running to its end removes nothing: one cancelled
/// while it was queued, one whose worker died and whose job failed here, or
/// one let go as cancelled when the server stopped. So, in each sweep, the
/// files under `imports/` are matched with the import jobs whose payload
/// names them, and a file goes when a job names it and every job that does
/// has ended: `done`, `failed` or `cancelled`, which
/// [`queue::is_legal_transition`] never leaves.
///
/// A file whose job is queued, held or interrupted is left for that job. A
/// file that no job names is an upload on its way in, whose job is not on the
/// queue yet, or the dump of a request that died before it queued its job:
/// the server stopped under the upload or in the moment between the two, or
/// let go of the request. The two look the same, and only the time tells
/// them apart (DBS-040). Nothing writes to the file but the request that
/// streams it, so the file goes once it has gone [`STAGED_STALE_AFTER`]
/// without a write. A request that streams, or one that paused for less than
/// that, keeps its file; one that is gone never comes back for it.
///
/// Nothing is read from the database while the directory holds no file.
///
/// No lock is taken on the rows. A job that ended is never reopened, and a
/// worker that still reads its file holds it open, which a removal does not
/// close.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read fails. A directory that
/// cannot be read is logged, and nothing is removed. A file no job names
/// whose time of last write cannot be read is logged, and left.
#[instrument(skip_all)]
pub async fn remove_staged_imports(
    db: &DatabaseConnection,
    data_dir: &str,
) -> Result<(), QueueError> {
    // Here alone, as in `queue::filtered`: next to `ActiveEnum`, the trait
    // would make that `as_enum` ambiguous elsewhere in this file.
    use sea_orm::sea_query::ExprTrait;

    let dir = match oxploy_domain::path::OxployPath::new(data_dir)
        .and_then(|base| base.resolve("imports"))
    {
        Ok(dir) => dir,
        Err(e) => {
            warn!(error = %e, "the imports directory could not be named, so the staged dumps that nothing will read were not looked for");
            return Ok(());
        }
    };
    let staged = staged_files(&dir).await;
    if staged.is_empty() {
        return Ok(());
    }
    let paths: Vec<String> = staged.iter().map(|path| path.display().to_string()).collect();
    let naming = job::Entity::find()
        .filter(job::Column::Kind.eq(JobKind::DatabaseImport))
        .filter(
            Expr::col(job::Column::Payload)
                .get_json_field("source")
                .cast_json_field("path")
                .is_in(paths),
        )
        .all(db)
        .await?;
    let mut readers: BTreeMap<String, Vec<JobStatus>> = BTreeMap::new();
    for naming in naming {
        let path = naming
            .payload
            .get("source")
            .and_then(|source| source.get("path"))
            .and_then(serde_json::Value::as_str);
        if let Some(path) = path {
            readers.entry(path.to_owned()).or_default().push(naming.status);
        }
    }
    for path in staged {
        let named = path.display().to_string();
        let unread_again = match readers.get(&named) {
            Some(statuses) => statuses.iter().all(|status| queue::is_final(*status)),
            // No job names it, so only the time tells an upload on its way in
            // from one whose request died (DBS-040).
            None => last_written_ago(&path).await.is_some_and(|ago| ago >= STAGED_STALE_AFTER),
        };
        if !unread_again {
            continue;
        }
        let whose = if readers.contains_key(&named) {
            "an import that will not read it"
        } else {
            "an upload whose request died before its job was queued"
        };
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {
                info!(path = %named, "the staged dump of {whose} was removed");
            }
            // Gone since the directory was read: its job or its request removed it.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!(path = %named, error = %e, "a staged dump that nothing will read could not be removed; it is removed at the next look");
            }
        }
    }
    Ok(())
}

/// How long ago the file at `path` was last written to.
///
/// `None` when that cannot be said, which leaves the file where it is: it is
/// gone since the directory was read, or its time of last write could not be
/// read, which is logged. A file dated later than now, because the clock was
/// put back, counts as written to a moment ago.
async fn last_written_ago(path: &Path) -> Option<Duration> {
    let modified = match tokio::fs::metadata(path).await.and_then(|metadata| metadata.modified()) {
        Ok(modified) => modified,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!(
                path = %path.display(),
                error = %e,
                "the time a staged dump that no job names was last written to could not be read; it is left, and looked at again"
            );
            return None;
        }
    };
    Some(SystemTime::now().duration_since(modified).unwrap_or_default())
}

/// The files under the imports directory `dir`. Only plain files count: a
/// directory or a symlink of such a name was not staged by an import. One
/// that is not there yet is not an error, and one that cannot be read is
/// logged, and nothing is returned.
async fn staged_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return files,
        Err(e) => {
            warn!(dir = %dir.display(), error = %e, "the imports directory could not be read for the dumps of the imports that ended");
            return files;
        }
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(e) => {
                warn!(dir = %dir.display(), error = %e, "the imports directory could not be read to its end for the dumps of the imports that ended");
                break;
            }
        };
        match entry.file_type().await {
            Ok(file_type) if file_type.is_file() => files.push(dir.join(entry.file_name())),
            Ok(_) => {}
            Err(e) => {
                warn!(path = %entry.path().display(), error = %e, "a staged dump could not be looked at");
            }
        }
    }
    files
}

/// What a deploy leaves under the temp dir while it runs. Each is named after
/// the deployment, behind the start of its name.
#[derive(Debug, Clone, Copy)]
enum Leftover {
    /// The clone of its repository: a directory.
    Clone,
    /// The file its private git key is written to.
    GitKey,
    /// The directory its registry login is kept in.
    RegistryLogin,
    /// The directory the plan `railpack prepare` writes is kept in.
    RailpackPlan,
    InjectedDockerfile,
}

impl Leftover {
    /// Each kind, with the start of the name it has under the temp dir.
    const NAMED: [(Self, &str); 5] = [
        (Self::Clone, BUILD_DIR_PREFIX),
        (Self::GitKey, GIT_KEY_FILE_PREFIX),
        (Self::RegistryLogin, REGISTRY_DIR_PREFIX),
        (Self::RailpackPlan, RAILPACK_DIR_PREFIX),
        (Self::InjectedDockerfile, DOCKERFILE_DIR_PREFIX),
    ];

    /// The kind of what a deploy left under the name `name`, and the
    /// deployment id the name carries after the start of it.
    fn named(name: &str) -> Option<(Self, &str)> {
        Self::NAMED
            .iter()
            .find_map(|&(kind, prefix)| Some((kind, name.strip_prefix(prefix)?)))
            .filter(|(_, deployment_id)| !deployment_id.is_empty())
    }

    /// Whether a deploy makes a directory of this kind, and not a file.
    const fn is_dir(self) -> bool {
        !matches!(self, Self::GitKey)
    }

    /// What it is called in the log.
    const fn what(self) -> &'static str {
        match self {
            Self::Clone => "clone",
            Self::GitKey => "git key",
            Self::RegistryLogin => "registry login",
            Self::RailpackPlan => "railpack plan",
            Self::InjectedDockerfile => "injected dockerfile",
        }
    }

    /// Remove one entry of this kind at `path`, and say so. One that is gone
    /// already is not an error.
    async fn remove(self, path: &Path) {
        let removed = if self.is_dir() {
            tokio::fs::remove_dir_all(path).await
        } else {
            tokio::fs::remove_file(path).await
        };
        match removed {
            Ok(()) => {
                info!(what = self.what(), path = %path.display(), "what a deploy no worker runs left was removed");
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!(what = self.what(), path = %path.display(), error = %e, "what a deploy no worker runs left could not be removed; it is removed at the next look");
            }
        }
    }
}

/// What the deploys left under the temp dir, by the deployment id its name
/// carries.
///
/// Only what a deploy makes counts: a directory for a clone, a registry
/// login or a Railpack plan, and a file for a git key. A symlink, or anything
/// else of such a name, was not made by a deploy, and is left alone.
async fn leftovers() -> BTreeMap<String, Vec<(Leftover, PathBuf)>> {
    let temp = std::env::temp_dir();
    let mut found = BTreeMap::new();
    let mut entries = match tokio::fs::read_dir(&temp).await {
        Ok(entries) => entries,
        Err(e) => {
            warn!(dir = %temp.display(), error = %e, "the temp dir could not be read for what the deploys no worker runs left");
            return found;
        }
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(e) => {
                warn!(dir = %temp.display(), error = %e, "the temp dir could not be read to its end for what the deploys no worker runs left");
                break;
            }
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some((kind, deployment_id)) = Leftover::named(&name) else {
            continue;
        };
        let made_by_a_deploy = match entry.file_type().await {
            Ok(file_type) => {
                if kind.is_dir() {
                    file_type.is_dir()
                } else {
                    file_type.is_file()
                }
            }
            Err(e) => {
                warn!(path = %entry.path().display(), error = %e, "what a deploy no worker runs left could not be looked at");
                false
            }
        };
        if made_by_a_deploy {
            found.entry(deployment_id.to_owned()).or_default().push((kind, entry.path()));
        }
    }
    found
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
        let message = match failed_job.payload.get("app_name").and_then(serde_json::Value::as_str) {
            Some(app_name) if event != NotificationEvent::ServerBackup => message.service(app_name),
            _ => message,
        };
        let message = match failed_job.payload.get("server_id").and_then(serde_json::Value::as_str)
        {
            Some(server_id) => message.server(server_id),
            None => message,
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
                "compose" | crate::backup::VOLUME_BACKUP_TYPE => NotificationEvent::VolumeBackup,
                "web-server" => NotificationEvent::ServerBackup,
                _ => NotificationEvent::DatabaseBackup,
            };
            (event, "backup")
        }
        JobKind::Restore => (NotificationEvent::DatabaseBackup, "database restore"),
        JobKind::VolumeRestore => (NotificationEvent::VolumeBackup, "volume restore"),
        JobKind::WebServerRestore => (NotificationEvent::ServerBackup, "web server restore"),
        JobKind::Deploy
        | JobKind::ComposeDeploy
        | JobKind::DatabaseDeploy
        | JobKind::Cleanup
        | JobKind::ResourceTransfer
        | JobKind::Build
        | JobKind::DatabaseImport
        | JobKind::ProxyUpgrade
        | JobKind::ProxyReconcile
        // Neither runs again after its worker died (`runs_again`): a second
        // reboot is never wanted, and an upgrade cut in half is left to an
        // admin. Neither is told of here either: they are no backup.
        | JobKind::ServerUpdate
        | JobKind::ServerReboot
        // The run of a server made at a cloud provider tells of its own
        // failure, naming the server the provider keeps until it is deleted.
        | JobKind::CloudProvision
        // The giving away of a server tells of its own failure on the row of
        // the server, which this instance still manages.
        | JobKind::ServerTransfer
        // Automation runs keep their outcome on their run row (AUT-001..010);
        // a dead worker's run is left for its row to tell of.
        | JobKind::AutomationProcedure
        | JobKind::AutomationAction
        | JobKind::AutomationRepo
        | JobKind::AutomationSync => {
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

/// What the server found when it started, and what it did with it.
///
/// That is the jobs whose worker stopped, the deployments that nothing can
/// resume, the cloud instances of the runs that stopped, and what the volume
/// backups that no worker runs stopped, which is started again.
///
/// The instances are looked for after the jobs are recovered, so that a job
/// put back on the queue is no longer held: nothing is live here, and every
/// instance that is left is ended. A run of the job that follows starts its
/// own.
///
/// # Errors
///
/// Returns the error of [`recover_stale`] or of [`cancel_never_resumed`].
#[instrument(skip_all)]
pub async fn at_boot(db: &DatabaseConnection) -> Result<Found, QueueError> {
    let jobs = recover_stale(db).await?;
    let never_resumed = cancel_never_resumed(db).await?;
    let cloud_instances_terminated = end_leftover_cloud_instances(db).await;
    // After recovery, so that a run whose worker was found gone is no longer
    // held, and what it stopped is started again before a worker claims a job.
    let volumes_let_go = let_go_stopped_volumes(db).await;
    fail_interrupted_post_deploy(db).await;
    if let Err(e) = oxploy_infra::db::services::ai_gateway::fail_interrupted_runs(db).await {
        warn!(error = %e, "the AI workflow runs left running could not be ended");
    }
    Ok(Found { jobs, never_resumed, cloud_instances_terminated, volumes_let_go })
}

/// End the post-deploy scan and screenshot rows a previous panel process left
/// `running`. They run off the job queue, so no worker heartbeat exists to
/// recover them; a panel that stopped mid-scan otherwise leaves a row saying
/// `running` for ever, and the scan cache skips it.
async fn fail_interrupted_post_deploy(db: &DatabaseConnection) {
    let now = chrono::Utc::now().naive_utc();
    let mut scans_failed = 0usize;
    let scans = match image_scan::Entity::find()
        .filter(image_scan::Column::Status.eq("running"))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "the running image scans could not be read at boot");
            Vec::new()
        }
    };
    for row in scans {
        let mut active: image_scan::ActiveModel = row.into();
        active.status = Set("failed".to_owned());
        active.error = Set(Some("interrupted: the panel stopped while the scan ran".to_owned()));
        active.finished_at = Set(Some(now));
        if active.update(db).await.is_ok() {
            scans_failed += 1;
        }
    }
    let mut screenshots_failed = 0usize;
    let shots = match deployment_screenshot::Entity::find()
        .filter(deployment_screenshot::Column::Status.eq("running"))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "the running deployment screenshots could not be read at boot");
            Vec::new()
        }
    };
    for row in shots {
        let mut active: deployment_screenshot::ActiveModel = row.into();
        active.status = Set("failed".to_owned());
        active.error =
            Set(Some("interrupted: the panel stopped while the screenshot ran".to_owned()));
        if active.update(db).await.is_ok() {
            screenshots_failed += 1;
        }
    }
    if scans_failed > 0 || screenshots_failed > 0 {
        info!(
            scans_failed,
            screenshots_failed,
            "ended the post-deploy checks the previous panel process left running"
        );
    }
}

/// Start again what the volume backups that no worker runs stopped, and say
/// how many are all started again. A look that fails is logged: the next sweep
/// makes it again.
async fn let_go_stopped_volumes(db: &DatabaseConnection) -> usize {
    match Box::pin(let_go_of_unheld_volumes(db)).await {
        Ok(let_go) => let_go,
        Err(e) => {
            warn!(
                error = %e,
                "what the volume backups no worker runs stopped could not be looked for; the next \
                 sweep looks again"
            );
            0
        }
    }
}

/// Terminate the cloud instances that belong to no live run, and say how
/// many ended. A look that fails is logged: the next sweep makes it again.
async fn end_leftover_cloud_instances(db: &DatabaseConnection) -> usize {
    match crate::cloud_builder::terminate_leftovers(db).await {
        Ok(ended) => ended,
        Err(e) => {
            warn!(
                error = %e,
                "the cloud instances that no run holds could not all be looked for; the next \
                 sweep looks again"
            );
            0
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use oxploy_test_support::db::create_test_db;
    use oxploy_test_support::skip_without_database;
    use sea_orm::EntityTrait;
    use serde_json::json;

    use super::*;
    use crate::queue::{Actor, NewJob};

    /// Lets the heartbeat of the claimed job go stale ([`STALE_AFTER`]),
    /// as a dead worker's job looks. Writing the heartbeat from here would
    /// trip the queue guard (`queue_status_is_written_by_the_transition_
    /// function_alone`), which only `queue.rs` may write the job table in.
    async fn age_heartbeat() {
        tokio::time::sleep(std::time::Duration::from_secs(35)).await;
    }

    async fn stored(db: &DatabaseConnection, id: &str) -> job::Model {
        job::Entity::find_by_id(id.to_owned()).one(db).await.unwrap().expect("the job row")
    }

    /// P02.S15/P02.S18 (JOB-026, JOB-029): the sweeper removes the clone, the
    /// git key and the registry login of a deploy no worker holds, and keeps
    /// them while a worker runs that deploy.
    #[tokio::test]
    async fn unheld_clones_are_removed_and_held_ones_kept() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let deploy = |server: &str, deployment: &str| {
            NewJob::new(
                JobKind::Deploy,
                json!({ "application_id": "app-1", "deployment_id": deployment, "app_name": "app" }),
                Some(server),
                Actor::System,
            )
            .unwrap()
        };
        let held = crate::queue::enqueue(&db, deploy("srv-held", "dep-held")).await.unwrap();
        let cancelled = crate::queue::enqueue(&db, deploy("srv-gone", "dep-gone")).await.unwrap();
        crate::queue::claim(&db, "worker-a").await.unwrap().expect("held claimed");
        crate::queue::claim(&db, "worker-b").await.unwrap().expect("gone claimed");
        crate::queue::transition(
            &db,
            &cancelled.id,
            JobStatus::Running,
            JobStatus::CancelRequested,
            crate::queue::Holder::Anyone,
            None,
        )
        .await
        .unwrap();
        crate::queue::transition(
            &db,
            &cancelled.id,
            JobStatus::CancelRequested,
            JobStatus::Cancelled,
            crate::queue::Holder::Worker("worker-b"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(stored(&db, &held.id).await.status, JobStatus::Running);

        let temp = std::env::temp_dir();
        let mut made: Vec<std::path::PathBuf> = Vec::new();
        for name in [
            "oxploy-build-dep-held",
            "oxploy-build-dep-gone",
            "oxploy-registry-dep-gone",
            "oxploy-git-key-dep-gone",
        ] {
            let path = temp.join(name);
            if name.starts_with("oxploy-git-key") {
                std::fs::write(&path, "key").unwrap();
            } else {
                std::fs::create_dir_all(&path).unwrap();
                std::fs::write(path.join("marker"), "x").unwrap();
            }
            made.push(path);
        }
        remove_unheld_clones(&db).await.unwrap();
        for name in ["oxploy-build-dep-gone", "oxploy-registry-dep-gone", "oxploy-git-key-dep-gone"]
        {
            assert!(!temp.join(name).exists(), "{name} was swept");
            made.retain(|p| p.file_name().unwrap().to_string_lossy() != name);
        }
        assert!(temp.join("oxploy-build-dep-held").exists(), "the held deploy keeps its clone");
        for path in &made {
            let _ = std::fs::remove_dir_all(path);
            let _ = std::fs::remove_file(path);
        }
    }

    /// P02.S13 (JOB-024): a cleanup whose worker died goes back on the
    /// queue once; a second death fails it.
    #[tokio::test]
    async fn interrupted_cleanup_requeues_once_then_fails() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let job = crate::queue::enqueue(
            &db,
            NewJob::new(
                JobKind::Cleanup,
                json!({ "server_id": "local", "prune_dangling": true, "min_age_hours": 24 }),
                Some("local"),
                Actor::Schedule("local".to_owned()),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        let claimed = crate::queue::claim(&db, "worker-a").await.unwrap().expect("claimed");
        assert_eq!(claimed.id, job.id);
        age_heartbeat().await;
        let recovered = recover_stale(&db).await.unwrap();
        assert_eq!(recovered.requeued.len(), 1, "back on the queue once");
        assert_eq!(recovered.failed.len(), 0);
        assert_eq!(stored(&db, &job.id).await.status, JobStatus::Queued);

        let claimed = crate::queue::claim(&db, "worker-a").await.unwrap().expect("claimed again");
        assert_eq!(claimed.attempt, 2);
        age_heartbeat().await;
        let recovered = recover_stale(&db).await.unwrap();
        assert_eq!(recovered.failed.len(), 1, "a second death fails it");
        let row = stored(&db, &job.id).await;
        assert_eq!(row.status, JobStatus::Failed);
        assert!(
            row.error.as_deref().unwrap_or_default().starts_with("interrupted"),
            "error: {:?}",
            row.error
        );
    }

    /// P02.S12 (JOB-023): a backup whose worker died is failed with the
    /// interrupted reason, never requeued.
    #[tokio::test]
    async fn interrupted_backup_fails_with_the_reason() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db().await;
        let job = crate::queue::enqueue(
            &db,
            NewJob::new(
                JobKind::Backup,
                json!({ "backup_id": "bk-1", "app_name": "app-1", "database_type": "postgres", "backup_type": "database", "destination_id": "dest-1", "service_name": "pg1", "database": "app" }),
                None,
                Actor::Schedule("bk-1".to_owned()),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        crate::queue::claim(&db, "worker-a").await.unwrap().expect("claimed");
        age_heartbeat().await;
        let recovered = recover_stale(&db).await.unwrap();
        assert_eq!(recovered.requeued.len(), 0, "a backup never runs again");
        assert_eq!(recovered.failed.len(), 1);
        let row = stored(&db, &job.id).await;
        assert_eq!(row.status, JobStatus::Failed);
        assert!(
            row.error.as_deref().unwrap_or_default().starts_with("interrupted:"),
            "error: {:?}",
            row.error
        );
    }
}
