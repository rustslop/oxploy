//! The job queue: the `job` table of decision D-06.
//!
//! A unit of long work is a row in `job`. [`enqueue`] puts one there,
//! [`claim`] gives it to one worker, and [`Worker::run_next`] runs it while
//! a [`Heartbeat`] keeps `heartbeat_at` young. The row outlives the process,
//! so work that was queued or running when the server stopped is still in
//! the table when it starts again.
//!
//! [`transition`] is the only writer of `job.status`. It refuses a move that
//! is not in the table of [`is_legal_transition`], and a move that ends a job
//! a worker holds unless that worker makes it. [`enqueue`] leaves the status
//! to the column's default, so no other code has to write it.
//!
//! A cancel is a move too. [`cancel_jobs`] cancels a queued job and asks a
//! running one to stop; [`Worker::run_next`] polls the row of the job it runs
//! and, when it reads `cancel_requested`, stops the job's
//! [`CancelScope`](crate::cancel::CancelScope), ends the job as `cancelled`
//! when its handler gave up, and as `done` or `failed` when it finished first.
//!
//! A worker can also let go of a job before its handler finishes, when the
//! server shuts down: [`Worker::run_next_releasable`] runs the job until
//! `release` ends, and then puts it back on the queue, so it runs again. A
//! job whose worker stopped heartbeating is found by
//! [`recovery`](crate::recovery), which interrupts it and takes it to what its
//! kind allows.
//!
//! A payload can hold secrets, such as a Git token or a database password.
//! Give it references where you can, and never log one: `Debug` of a job
//! does not print the payload.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt as _;
use oxploy_domain::service_dependency::ServiceRef;
use oxploy_infra::db::entities::enums::{DeploymentStatus, JobActor, JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::entities::{backup_execution, deployment, volume_backup_execution};
use oxploy_infra::db::services::core::generate_id;
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::sea_query::{Expr, LockBehavior, LockType, SimpleExpr};
use sea_orm::{
    ActiveEnum, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    DatabaseTransaction, EntityTrait, NotSet, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    Select, Set, Statement, TransactionTrait,
};
use serde::Serialize;
use time::OffsetDateTime;
use tracing::{debug, info, instrument, warn};

use crate::cancel::CancelScope;
use crate::{JobError, JobResult, concurrency};

/// How often a worker refreshes `heartbeat_at` while it runs a job.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);

/// How often a worker reads the row of the job it runs, to see whether it
/// was asked to stop.
pub const CANCEL_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Transaction-scoped lock namespace for serializing concurrent build claims on
/// the same server so two workers cannot exceed `builds_concurrency` before
/// either commits `running`.
const CLAIM_LOCK_NAMESPACE: i32 = 0x4f58_5143;

/// Transaction-scoped lock namespace for serializing concurrent build enqueues
/// on the same server so two requests cannot exceed `deployment_queue_limit`
/// before either commits `queued`.
const ENQUEUE_LOCK_NAMESPACE: i32 = 0x4f58_5145;

/// Error of a queue operation.
#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    /// The state machine has no such move.
    #[error("a job cannot move from {from} to {to}")]
    IllegalTransition {
        /// The state the job is in.
        from: JobStatus,
        /// The state it was asked to move to.
        to: JobStatus,
    },
    /// Only a worker may make the move, and the job is not held by that one.
    #[error("only the worker holding job {job_id} may move it from {from} to {to}")]
    NotHolder {
        /// The job.
        job_id: String,
        /// The state the job is in.
        from: JobStatus,
        /// The state it was asked to move to.
        to: JobStatus,
    },
    /// The job was not in the state the caller expected.
    #[error("job {job_id} is no longer {expected}")]
    Conflict {
        /// The job.
        job_id: String,
        /// The state the caller expected.
        expected: JobStatus,
    },
    /// No job has that id.
    #[error("job {0} not found")]
    NotFound(String),
    /// The server has reached its configured `deployment_queue_limit`.
    #[error(
        "deployment queue is full for server {server} ({queued}/{limit} queued); wait for existing deployments to finish"
    )]
    QueueFull {
        /// The target server id, or `"local"` when the job has no server id.
        server: String,
        /// How many build jobs are currently waiting in `queued` for that server.
        queued: u64,
        /// The server's effective `deployment_queue_limit`.
        limit: i32,
    },
    /// The database refused the operation.
    #[error(transparent)]
    Database(#[from] sea_orm::DbErr),
    /// The payload could not be turned into JSON.
    #[error("the payload is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Who is changing a job's status, and so who may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder<'a> {
    /// No worker needs to hold the job: cancelling a queued job, asking a
    /// running one to stop, or recording that its worker died.
    Anyone,
    /// The worker that claimed the job. A move that ends a held job only
    /// succeeds while `locked_by` still names it, so a worker that lost a job
    /// cannot finish the next worker's run of it.
    Worker(&'a str),
}

/// A job to put on the queue, before it has an id.
#[derive(Clone)]
pub struct NewJob {
    kind: JobKind,
    payload: serde_json::Value,
    server_id: Option<String>,
    run_after: Option<OffsetDateTime>,
    actor: Actor,
    target: Option<String>,
}

/// Who put a job on the queue, for the task history (JOB-017).
///
/// Every enqueue names its actor: the constructor of [`NewJob`] takes one, so
/// a path that starts a task cannot forget to say who started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A user with a session.
    User(String),
    /// A user through an API key.
    ApiKey(String),
    /// The public deploy-by-token route; the application it deploys.
    DeployToken(String),
    /// A Git provider webhook; the provider.
    Webhook(String),
    /// A cron schedule; its id.
    Schedule(String),
    /// The server itself.
    System,
}

impl Actor {
    /// The two columns the actor is stored in.
    fn columns(&self) -> (Option<JobActor>, Option<String>) {
        match self {
            Self::User(id) => (Some(JobActor::User), Some(id.clone())),
            Self::ApiKey(id) => (Some(JobActor::ApiKey), Some(id.clone())),
            Self::DeployToken(id) => (Some(JobActor::DeployToken), Some(id.clone())),
            Self::Webhook(id) => (Some(JobActor::Webhook), Some(id.clone())),
            Self::Schedule(id) => (Some(JobActor::Schedule), Some(id.clone())),
            Self::System => (Some(JobActor::System), None),
        }
    }
}

/// What a job acts on, read from the keys of its payload that name a thing
/// and hold no secret. The whole payload is never shown, because it can hold
/// one (JOB-003).
fn target_of(kind: JobKind, payload: &serde_json::Value) -> Option<String> {
    fn text<'a>(payload: &'a serde_json::Value, key: &str) -> Option<&'a str> {
        payload.get(key).and_then(serde_json::Value::as_str).filter(|s| !s.is_empty())
    }
    let app_name = text(payload, "app_name");
    let named = |head: &str, name: Option<&str>| {
        Some(name.map_or_else(|| head.to_owned(), |name| format!("{head}:{name}")))
    };
    match kind {
        JobKind::Deploy => {
            let head =
                if payload.get("is_preview").and_then(serde_json::Value::as_bool) == Some(true) {
                    "preview"
                } else {
                    "application"
                };
            named(head, app_name)
        }
        JobKind::ComposeDeploy => named("compose", app_name),
        JobKind::DatabaseDeploy | JobKind::DatabaseImport => {
            let engine = text(payload, "database_type").unwrap_or("database");
            named(engine, text(payload, "database_id"))
        }
        JobKind::Backup => named("backup", app_name),
        JobKind::Restore => named("restore", app_name),
        JobKind::VolumeRestore => named("volume", text(payload, "volume_name").or(app_name)),
        JobKind::WebServerRestore => named("web-server", app_name),
        JobKind::Cleanup => named("server", text(payload, "server_id")),
        JobKind::ResourceTransfer => {
            let head = text(payload, "operation").unwrap_or("transfer");
            named(head, app_name.or_else(|| text(payload, "transfer_id")))
        }
        JobKind::Build => named("build", text(payload, "build_name")),
        JobKind::ProxyUpgrade => {
            Some(format!("proxy:v{}", text(payload, "version").unwrap_or_default()))
        }
        JobKind::ProxyReconcile => Some("proxy:reconcile".to_owned()),
        JobKind::ServerUpdate | JobKind::ServerReboot => {
            named("server", text(payload, "server_id"))
        }
        JobKind::CloudProvision => named("cloud-server", text(payload, "server_id")),
        JobKind::ServerTransfer => named("server-transfer", text(payload, "server_id")),
        JobKind::AutomationProcedure => named("procedure", text(payload, "run_id")),
        JobKind::AutomationAction => named("action", text(payload, "action_id")),
        JobKind::AutomationRepo => named("repo", text(payload, "repo_id")),
        JobKind::AutomationSync => named("sync", text(payload, "sync_id")),
    }
}

impl NewJob {
    /// A job that is due now, started by `actor`.
    ///
    /// # Errors
    ///
    /// Returns [`QueueError::Json`] if the payload cannot be turned into JSON.
    pub fn new(
        kind: JobKind,
        payload: impl Serialize,
        server_id: Option<&str>,
        actor: Actor,
    ) -> Result<Self, QueueError> {
        let payload = serde_json::to_value(payload)?;
        let target = target_of(kind, &payload);
        Ok(Self {
            kind,
            payload,
            server_id: server_id.filter(|id| !id.is_empty()).map(str::to_owned),
            run_after: None,
            actor,
            target,
        })
    }

    /// Makes the job due at `at` instead of now.
    #[must_use]
    pub fn run_after(mut self, at: OffsetDateTime) -> Self {
        self.run_after = Some(at);
        self
    }

    /// Names what the job acts on in the task history, in place of what
    /// [`target_of`] reads from the payload. It must hold no secret.
    #[must_use]
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    /// Carries the rest of a dependency cascade under `cascade`: the
    /// services still to be deployed, in order.
    ///
    /// Each is deployed once this job's own deploy is healthy (APP-022). A
    /// worker that ends this job well queues the first of them with what
    /// follows it.
    #[must_use]
    pub fn with_cascade(mut self, cascade: &[ServiceRef]) -> Self {
        if let serde_json::Value::Object(payload) = &mut self.payload
            && !cascade.is_empty()
            && let Ok(rest) = serde_json::to_value(cascade)
        {
            payload.insert(CASCADE_KEY.to_owned(), rest);
        }
        self
    }
}

/// The payload key [`NewJob::with_cascade`] writes.
pub const CASCADE_KEY: &str = "cascade";

impl std::fmt::Debug for NewJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewJob")
            .field("kind", &self.kind)
            .field("payload", &"<not printed: it can hold secrets>")
            .field("server_id", &self.server_id)
            .field("run_after", &self.run_after)
            .field("actor", &self.actor)
            .field("target", &self.target)
            .finish()
    }
}

/// Serialize concurrent queue-capacity checks for the same server within the
/// enclosing database transaction. Released automatically when the transaction
/// commits or rolls back.
async fn lock_server_scope<C: ConnectionTrait>(
    tx: &C,
    namespace: i32,
    server_id: Option<&str>,
) -> Result<(), QueueError> {
    let key = server_id.filter(|sid| !sid.is_empty()).unwrap_or("");
    let _ = tx
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pg_advisory_xact_lock($1::integer, hashtext(current_schema() || ':' || $2))",
            [namespace.into(), key.into()],
        ))
        .await?;
    Ok(())
}

async fn count_active_builds<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
) -> Result<u64, QueueError> {
    let mut query = job::Entity::find()
        .filter(job::Column::Status.is_in([JobStatus::Running, JobStatus::CancelRequested]))
        .filter(job::Column::Kind.is_in([JobKind::Deploy, JobKind::ComposeDeploy, JobKind::Build]));
    query = match server_id.filter(|sid| !sid.is_empty()) {
        Some(sid) => query.filter(job::Column::ServerId.eq(sid)),
        None => query.filter(job::Column::ServerId.is_null()),
    };
    Ok(query.count(db).await?)
}

async fn count_queued_builds<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
) -> Result<u64, QueueError> {
    let mut query = job::Entity::find()
        .filter(job::Column::Status.eq(JobStatus::Queued))
        .filter(job::Column::Kind.is_in([JobKind::Deploy, JobKind::ComposeDeploy, JobKind::Build]));
    query = match server_id.filter(|sid| !sid.is_empty()) {
        Some(sid) => query.filter(job::Column::ServerId.eq(sid)),
        None => query.filter(job::Column::ServerId.is_null()),
    };
    Ok(query.count(db).await?)
}

/// Put a job on the queue.
///
/// The row starts as `queued` with attempt 0, through the column defaults.
///
/// Build jobs (`deploy`, `compose_deploy`) check the target server's
/// `deployment_queue_limit` (falling back to `web_server_settings`) inside a
/// transaction and fail with [`QueueError::QueueFull`] once the server already
/// has that many build jobs waiting in `queued`.
///
/// A caller that writes rows which must exist only with the job, such as the
/// `deployment` row made for it, puts the job on the queue with
/// [`enqueue_in`] inside its own transaction instead.
///
/// # Errors
///
/// Returns [`QueueError::QueueFull`] if the server's deployment queue is at
/// capacity, or [`QueueError::Database`] if the row cannot be inserted.
#[instrument(skip_all, fields(kind = %job.kind, server_id = ?job.server_id))]
pub async fn enqueue(db: &DatabaseConnection, job: NewJob) -> Result<job::Model, QueueError> {
    if !concurrency::is_build_kind(job.kind) {
        return insert_job(db, job).await;
    }
    let tx = db.begin().await?;
    let inserted = match enqueue_in(&tx, job).await {
        Ok(inserted) => inserted,
        Err(error) => {
            tx.rollback().await?;
            return Err(error);
        }
    };
    tx.commit().await?;
    Ok(inserted)
}

/// [`enqueue`] inside a transaction the caller owns.
///
/// What the caller wrote in that transaction stays only if the job is put on
/// the queue: when the job is refused or its row cannot be inserted, the
/// caller's transaction rolls back and the `deployment` row made for the job
/// goes with it (JOB-022).
///
/// A build job takes its server's enqueue lock here, and holds it until the
/// caller's transaction ends, so that transaction should do little more than
/// this.
///
/// # Errors
///
/// Returns [`QueueError::QueueFull`] if the server's deployment queue is at
/// capacity, or [`QueueError::Database`] if the row cannot be inserted.
#[instrument(skip_all, fields(kind = %job.kind, server_id = ?job.server_id))]
pub async fn enqueue_in(tx: &DatabaseTransaction, job: NewJob) -> Result<job::Model, QueueError> {
    if concurrency::is_build_kind(job.kind) {
        let server = job.server_id.as_deref();
        lock_server_scope(tx, ENQUEUE_LOCK_NAMESPACE, server).await?;
        let limit = concurrency::effective_queue_limit(tx, server).await?;
        let queued = count_queued_builds(tx, server).await?;
        if queued >= u64::try_from(limit).unwrap_or(1) {
            return Err(QueueError::QueueFull {
                server: job.server_id.clone().unwrap_or_else(|| "local".to_owned()),
                queued,
                limit,
            });
        }
    }
    insert_job(tx, job).await
}

/// Insert the row of `job` as it is, with no status of its own: the column's
/// default puts it in `queued`.
async fn insert_job<C: ConnectionTrait>(db: &C, job: NewJob) -> Result<job::Model, QueueError> {
    let (actor_type, actor_id) = job.actor.columns();
    let row = job::ActiveModel {
        id: Set(generate_id()),
        kind: Set(job.kind),
        payload: Set(job.payload),
        server_id: Set(job.server_id),
        run_after: job.run_after.map_or(NotSet, Set),
        status: NotSet,
        attempt: NotSet,
        locked_by: NotSet,
        heartbeat_at: NotSet,
        created_at: NotSet,
        started_at: NotSet,
        finished_at: NotSet,
        error: NotSet,
        actor_type: Set(actor_type),
        actor_id: Set(actor_id),
        target: Set(job.target),
        duration_ms: NotSet,
        result: NotSet,
    };

    Ok(job::Entity::insert(row).exec_with_returning(db).await?)
}

/// The job with that id, if it exists.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read fails.
#[instrument(skip_all, fields(job_id))]
pub async fn find_job(
    db: &DatabaseConnection,
    job_id: &str,
) -> Result<Option<job::Model>, QueueError> {
    Ok(job::Entity::find_by_id(job_id.to_owned()).one(db).await?)
}

/// The states a job is in while it is in the queue: waiting for a worker, or
/// being run by one. A job in any other state has left it.
pub const IN_QUEUE: [JobStatus; 3] =
    [JobStatus::Queued, JobStatus::Running, JobStatus::CancelRequested];

/// The kinds whose job deploys something and so has a `deployment` row: an
/// application or preview deployment, a compose deployment, or a database
/// deployment. Together they are the deployment queue.
pub const DEPLOYMENT_KINDS: [JobKind; 3] =
    [JobKind::Deploy, JobKind::ComposeDeploy, JobKind::DatabaseDeploy];

/// Which deployments of an application a [`JobFilter`] is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PreviewScope<'a> {
    /// Every job, previews included.
    #[default]
    Any,
    /// Only the jobs that name no preview: production deployments.
    Production,
    /// Only the jobs of the preview deployment with that id.
    Preview(&'a str),
}

/// Which jobs a listing or a bulk cancel is about. A field that is set must
/// match; a field left empty matches every job.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobFilter<'a> {
    /// Production deployments, one preview deployment's, or either.
    pub preview: PreviewScope<'a>,
    /// The server the work runs on (`server_id`).
    pub server_id: Option<&'a str>,
    /// The application the payload names (`application_id`).
    pub application_id: Option<&'a str>,
    /// The compose the payload names (`compose_id`).
    pub compose_id: Option<&'a str>,
    /// Only jobs whose payload names one of these deployments (`deployment_id`).
    pub deployment_ids: Option<&'a [String]>,
    /// Only jobs of these kinds; empty matches every kind.
    pub kinds: &'a [JobKind],
    /// Only jobs in one of these states; empty matches every state.
    pub statuses: &'a [JobStatus],
}

/// A field of a job's payload, as text: `payload ->> key`.
fn payload_field(key: &str) -> SimpleExpr {
    Expr::col(job::Column::Payload).cast_json_field(key)
}

/// Every job that matches `filter`, oldest first.
fn filtered(filter: &JobFilter<'_>) -> Select<job::Entity> {
    // Here alone: next to `ActiveEnum`, which has its own `as_enum`, the trait
    // would make that call ambiguous elsewhere in this file.
    use sea_orm::sea_query::ExprTrait;

    let mut query = job::Entity::find();
    if let Some(server_id) = filter.server_id {
        query = query.filter(job::Column::ServerId.eq(server_id));
    }
    if let Some(application_id) = filter.application_id {
        query = query.filter(payload_field("application_id").eq(application_id));
    }
    if let Some(compose_id) = filter.compose_id {
        query = query.filter(payload_field("compose_id").eq(compose_id));
    }
    // `->>` gives SQL NULL for a key that is absent and for a JSON null, so
    // both spellings of "no preview" match.
    match filter.preview {
        PreviewScope::Any => {}
        PreviewScope::Production => {
            query = query.filter(payload_field("preview_deployment_id").is_null());
        }
        PreviewScope::Preview(id) => {
            query = query.filter(payload_field("preview_deployment_id").eq(id));
        }
    }
    if let Some(ids) = filter.deployment_ids {
        query = query.filter(payload_field("deployment_id").is_in(ids.iter().map(String::as_str)));
    }
    if !filter.statuses.is_empty() {
        query = query.filter(job::Column::Status.is_in(filter.statuses.iter().copied()));
    }
    if !filter.kinds.is_empty() {
        query = query.filter(job::Column::Kind.is_in(filter.kinds.iter().copied()));
    }
    query.order_by_asc(job::Column::CreatedAt).order_by_asc(job::Column::Id)
}

/// The jobs that match `filter`, oldest first.
///
/// The deployment queue is [`DEPLOYMENT_KINDS`] in the states of [`IN_QUEUE`].
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read fails.
#[instrument(
    skip_all,
    fields(server_id = ?filter.server_id, application_id = ?filter.application_id, compose_id = ?filter.compose_id)
)]
pub async fn list_jobs<C: ConnectionTrait>(
    db: &C,
    filter: JobFilter<'_>,
) -> Result<Vec<job::Model>, QueueError> {
    Ok(filtered(&filter).all(db).await?)
}

/// How many jobs the table holds in one kind and one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobCount {
    /// The kind of the jobs.
    pub kind: JobKind,
    /// The state they are in.
    pub status: JobStatus,
    /// How many rows there are.
    pub count: i64,
}

/// How many jobs the table holds, for each kind and state that has a job.
///
/// `GET /metrics` reads the queue from this (OBS-013): the states of
/// [`IN_QUEUE`] give its depth, and the others say how many jobs of each kind
/// ended how.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read fails.
#[instrument(skip_all)]
pub async fn count_jobs_by_kind_and_status<C: ConnectionTrait>(
    db: &C,
) -> Result<Vec<JobCount>, QueueError> {
    let rows = db
        .query_all(Statement::from_string(
            DatabaseBackend::Postgres,
            r#"SELECT "kind"::text, "status"::text, COUNT(*) FROM "job" GROUP BY "kind", "status""#,
        ))
        .await?;
    let mut counts = Vec::with_capacity(rows.len());
    for row in rows {
        let kind = row.try_get_by_index::<String>(0).map_err(sea_orm::DbErr::from)?;
        let status = row.try_get_by_index::<String>(1).map_err(sea_orm::DbErr::from)?;
        counts.push(JobCount {
            kind: JobKind::try_from_value(&kind)?,
            status: JobStatus::try_from_value(&status)?,
            count: row.try_get_by_index::<i64>(2).map_err(sea_orm::DbErr::from)?,
        });
    }
    Ok(counts)
}

/// What [`cancel_jobs`] did.
#[derive(Debug, Default)]
pub struct Cancelled {
    /// Jobs that were waiting and are now `cancelled`.
    pub cancelled: Vec<job::Model>,
    /// Jobs a worker is running, asked to stop (`cancel_requested`) by this
    /// call or by an earlier one. The worker ends them.
    pub stopping: Vec<job::Model>,
}

/// Ask the worker holding job `id` to stop. Returns the job as it is now
/// when it is asked, and `None` when no worker holds it, or it was asked
/// already and has finished since.
async fn ask_to_stop<C: ConnectionTrait>(
    db: &C,
    job_id: &str,
) -> Result<Option<job::Model>, QueueError> {
    let Some(current) = job::Entity::find_by_id(job_id.to_owned()).one(db).await? else {
        return Ok(None);
    };
    if current.status == JobStatus::CancelRequested {
        return Ok(Some(current));
    }
    if current.status != JobStatus::Running {
        return Ok(None);
    }
    match transition(
        db,
        job_id,
        JobStatus::Running,
        JobStatus::CancelRequested,
        Holder::Anyone,
        None,
    )
    .await
    {
        Ok(row) => Ok(Some(row)),
        // It finished, or its worker let go of it, first.
        Err(QueueError::Conflict { .. } | QueueError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Cancel each of `jobs` that is still in the queue, and say what became of
/// them.
///
/// A `queued` job is moved to `cancelled`. A `running` one is moved to
/// `cancel_requested`, which asks the worker holding it to stop; one already
/// asked is only counted. A job the caller read as queued that a worker
/// claimed since is asked to stop instead, and a job that finished since is
/// left alone. Each move is [`transition`]'s, so a linked `deployment` row
/// follows its job.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a move or a read fails, and any other
/// error of a move that the job changing state first does not explain.
#[instrument(skip_all, fields(jobs = jobs.len()))]
pub async fn cancel_jobs<C: ConnectionTrait>(
    db: &C,
    jobs: Vec<job::Model>,
) -> Result<Cancelled, QueueError> {
    let mut outcome = Cancelled::default();
    for job in jobs {
        match job.status {
            JobStatus::CancelRequested => outcome.stopping.push(job),
            JobStatus::Running => {
                if let Some(row) = ask_to_stop(db, &job.id).await? {
                    outcome.stopping.push(row);
                }
            }
            JobStatus::Queued => {
                match transition(
                    db,
                    &job.id,
                    JobStatus::Queued,
                    JobStatus::Cancelled,
                    Holder::Anyone,
                    None,
                )
                .await
                {
                    Ok(row) => {
                        debug!(job_id = %row.id, kind = %row.kind, "queued job cancelled");
                        outcome.cancelled.push(row);
                    }
                    // A worker claimed it first: it is running now, so ask
                    // that worker to stop instead.
                    Err(QueueError::Conflict { .. }) => {
                        if let Some(row) = ask_to_stop(db, &job.id).await? {
                            outcome.stopping.push(row);
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            // Finished, or interrupted and waiting to be put back.
            JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted => {
            }
        }
    }
    Ok(outcome)
}

/// Cancel the jobs that match `filter` and are still in the queue.
///
/// [`cancel_jobs`] says what became of them. The `statuses` of `filter`
/// narrow them to the ones waiting only, or to the ones a worker is running;
/// left empty, it is both.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read or a move fails.
#[instrument(
    skip_all,
    fields(server_id = ?filter.server_id, application_id = ?filter.application_id, compose_id = ?filter.compose_id)
)]
pub async fn request_cancel<C: ConnectionTrait>(
    db: &C,
    filter: JobFilter<'_>,
) -> Result<Cancelled, QueueError> {
    let jobs = filtered(&filter).all(db).await?;
    cancel_jobs(db, jobs).await
}

/// Cancel every `queued` job that matches `filter`, and return the jobs
/// cancelled.
///
/// Each move is [`transition`]'s, so a linked `deployment` row becomes
/// `cancelled` with its job. A job a worker holds is never matched, and one a
/// worker claims while this runs is left to it: its move finds the row no
/// longer `queued` and changes nothing.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a move fails.
#[instrument(
    skip_all,
    fields(server_id = ?filter.server_id, application_id = ?filter.application_id, compose_id = ?filter.compose_id)
)]
pub async fn cancel_queued<C: ConnectionTrait>(
    db: &C,
    filter: JobFilter<'_>,
) -> Result<Vec<job::Model>, QueueError> {
    let mut waiting = filter;
    waiting.statuses = &[JobStatus::Queued];
    let mut cancelled = Vec::new();
    for queued in filtered(&waiting).all(db).await? {
        match transition(
            db,
            &queued.id,
            JobStatus::Queued,
            JobStatus::Cancelled,
            Holder::Anyone,
            None,
        )
        .await
        {
            Ok(row) => {
                debug!(job_id = %row.id, kind = %row.kind, "queued job cancelled");
                cancelled.push(row);
            }
            // A worker claimed it first. It is running now, and is left alone.
            Err(QueueError::Conflict { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(cancelled)
}

/// May a job in `from` move to `to`?
///
/// These are the moves, and why each exists:
///
/// | From | To | Why |
/// |---|---|---|
/// | `queued` | `running` | A worker claims the job. |
/// | `queued` | `cancelled` | It is cancelled before a worker takes it. |
/// | `running` | `done`, `failed` | The worker finished it. |
/// | `running` | `cancel_requested` | It is asked to stop while it runs. |
/// | `running` | `queued` | The worker lets go of it, at shutdown or for a retry. |
/// | `running` | `interrupted` | Its worker stopped heartbeating. |
/// | `cancel_requested` | `cancelled` | The worker stopped it. |
/// | `cancel_requested` | `done`, `failed` | It finished before the stop landed. |
/// | `cancel_requested` | `interrupted` | Asked to stop, and then its worker stopped heartbeating. |
/// | `interrupted` | `queued` | It is put back, to run once more. |
/// | `interrupted` | `failed` | It cannot safely run again, so it fails with a reason. |
///
/// Everything else is refused. A finished job is never reopened, a running
/// job is not cancelled behind its worker's back, and a job is not claimed
/// from any state but `queued`.
#[must_use]
pub fn is_legal_transition(from: JobStatus, to: JobStatus) -> bool {
    use JobStatus::{CancelRequested, Cancelled, Done, Failed, Interrupted, Queued, Running};
    matches!(
        (from, to),
        (Queued, Running | Cancelled)
            | (Running, Queued | CancelRequested | Done | Failed | Interrupted)
            | (CancelRequested, Cancelled | Done | Failed | Interrupted)
            | (Interrupted, Queued | Failed)
    )
}

/// Does a worker hold the job, so that only that worker may end it?
pub(crate) fn is_held(status: JobStatus) -> bool {
    matches!(status, JobStatus::Running | JobStatus::CancelRequested)
}

/// Does the state end the job, so that `finished_at` is stamped?
pub(crate) fn is_final(status: JobStatus) -> bool {
    matches!(status, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled)
}

/// The only writer of `job.status`.
///
/// It runs on any connection, so a caller can make a move inside a
/// transaction it has begun.
///
/// The move is one statement that finds the row by its id, by the state the
/// caller expects it to be in, and, for a job a worker holds, by the worker
/// that holds it. So two callers cannot move the same job at once: the
/// second one gets [`QueueError::Conflict`] or [`QueueError::NotHolder`]
/// and changes nothing.
///
/// Along with the status it writes what the move implies:
///
/// - `running`: `locked_by` is the worker, `attempt` counts one more, and
///   `started_at` and `heartbeat_at` are now.
/// - `done`, `failed`, `cancelled`: `finished_at` is now and `error` is the
///   reason given, or none.
/// - `queued`: `locked_by` and `heartbeat_at` are cleared.
/// - A reason given with any other move is written to `error`.
///
/// # Errors
///
/// Returns [`QueueError::IllegalTransition`] if the move is not legal,
/// [`QueueError::NotHolder`] if it needs the holding worker and was made
/// without it, [`QueueError::Conflict`] if the job is no longer in `from`,
/// [`QueueError::NotFound`] if no job has that id, and
/// [`QueueError::Database`] if the statement fails.
#[instrument(skip_all, fields(job_id, from, to))]
pub async fn transition<C: ConnectionTrait>(
    db: &C,
    job_id: &str,
    from: JobStatus,
    to: JobStatus,
    holder: Holder<'_>,
    error: Option<&str>,
) -> Result<job::Model, QueueError> {
    move_to(db, job_id, from, to, holder, error).await
}

/// [`transition`], on any connection: a claim makes its move while it holds
/// the row lock, inside the claim's transaction.
async fn move_to<C: ConnectionTrait>(
    db: &C,
    job_id: &str,
    from: JobStatus,
    to: JobStatus,
    holder: Holder<'_>,
    error: Option<&str>,
) -> Result<job::Model, QueueError> {
    if !is_legal_transition(from, to) {
        return Err(QueueError::IllegalTransition { from, to });
    }

    // A claim is made by a worker. So is every move that ends a job a worker
    // holds; anyone may ask it to stop, or record that its worker died.
    let held = is_held(from);
    let ends_the_hold = held && !matches!(to, JobStatus::CancelRequested | JobStatus::Interrupted);
    let worker = match holder {
        Holder::Worker(worker) => Some(worker),
        Holder::Anyone if to == JobStatus::Running || ends_the_hold => {
            return Err(QueueError::NotHolder { job_id: job_id.to_owned(), from, to });
        }
        Holder::Anyone => None,
    };

    let mut update = job::Entity::update_many()
        .col_expr(job::Column::Status, to.as_enum())
        .filter(job::Column::Id.eq(job_id))
        .filter(job::Column::Status.eq(from));
    // A held job is found by the worker that holds it.
    let checked = match (held, worker) {
        (true, Some(worker)) => {
            update = update.filter(job::Column::LockedBy.eq(worker));
            Some(worker)
        }
        _ => None,
    };
    if to == JobStatus::Running {
        update = update
            .col_expr(job::Column::LockedBy, Expr::value(worker))
            .col_expr(job::Column::Attempt, Expr::col(job::Column::Attempt).add(1))
            .col_expr(job::Column::StartedAt, Expr::current_timestamp().into())
            .col_expr(job::Column::HeartbeatAt, Expr::current_timestamp().into());
    }
    if is_final(to) {
        update = update
            .col_expr(job::Column::FinishedAt, Expr::current_timestamp().into())
            .col_expr(job::Column::Error, Expr::value(error.map(str::to_owned)));
    } else if let Some(error) = error {
        update = update.col_expr(job::Column::Error, Expr::value(error.to_owned()));
    }
    if to == JobStatus::Queued {
        update = update
            .col_expr(job::Column::LockedBy, Expr::value(Option::<String>::None))
            .col_expr(job::Column::HeartbeatAt, Expr::value(Option::<OffsetDateTime>::None));
    }
    // A job that leaves its worker for good has run since that worker claimed
    // it, so that time is added to `duration_ms`. One whose worker died is not
    // measured: nobody knows how long it ran before that.
    if ends_the_hold {
        update = update.col_expr(
            job::Column::DurationMs,
            Expr::cust(
                "\"duration_ms\" + GREATEST(0, (EXTRACT(EPOCH FROM (CURRENT_TIMESTAMP - \"started_at\")) * 1000)::bigint)",
            ),
        );
    }

    let mut rows = update.exec_with_returning(db).await?;
    if let Some(row) = rows.pop() {
        sync_deployment_status(db, &row, to, error).await?;
        sync_backup_execution(db, &row, to, error).await?;
        return Ok(row);
    }

    // Nothing matched. Say which condition the row failed.
    let row = job::Entity::find_by_id(job_id.to_owned()).one(db).await?;
    Err(match row {
        None => QueueError::NotFound(job_id.to_owned()),
        Some(row) if row.status != from => {
            QueueError::Conflict { job_id: job_id.to_owned(), expected: from }
        }
        Some(row) if checked.is_some_and(|worker| row.locked_by.as_deref() != Some(worker)) => {
            QueueError::NotHolder { job_id: job_id.to_owned(), from, to }
        }
        Some(_) => QueueError::Conflict { job_id: job_id.to_owned(), expected: from },
    })
}

/// Keep a linked `deployment` row in lock-step with its `job` row (JOB-013).
///
/// Any job whose JSON payload carries a non-empty `"deployment_id"` string
/// updates that `deployment` row's `status` (and timestamps / `error_message`)
/// whenever [`move_to`] moves the job into a state with a corresponding
/// [`DeploymentStatus`].
async fn sync_deployment_status<C: ConnectionTrait>(
    db: &C,
    row: &job::Model,
    to: JobStatus,
    error: Option<&str>,
) -> Result<(), QueueError> {
    let deployment_status = match to {
        JobStatus::Running => Some(DeploymentStatus::Running),
        JobStatus::Done => Some(DeploymentStatus::Done),
        JobStatus::Failed => Some(DeploymentStatus::Error),
        JobStatus::Cancelled => Some(DeploymentStatus::Cancelled),
        JobStatus::Queued | JobStatus::CancelRequested | JobStatus::Interrupted => None,
    };
    let Some(deployment_status) = deployment_status else {
        return Ok(());
    };
    let Some(deployment_id) = row
        .payload
        .get("deployment_id")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };

    let now = OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let mut update = deployment::Entity::update_many()
        .col_expr(deployment::Column::Status, deployment_status.as_enum())
        .filter(deployment::Column::DeploymentId.eq(deployment_id));

    match deployment_status {
        DeploymentStatus::Running => {
            update = update.col_expr(deployment::Column::StartedAt, Expr::value(Some(now)));
        }
        DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled => {
            update = update.col_expr(deployment::Column::FinishedAt, Expr::value(Some(now)));
            if let Some(msg) = error {
                update = update
                    .col_expr(deployment::Column::ErrorMessage, Expr::value(Some(msg.to_owned())));
            }
        }
    }

    update.exec(db).await?;
    // A finished deploy purges the project's asset cache (P25.S04):
    // best effort, logged, never allowed to fail the completed job.
    if deployment_status == DeploymentStatus::Done
        && let Err(error) = crate::edge_cache::purge_after_deploy(db, deployment_id).await
    {
        tracing::warn!(error = %error, deployment_id = %deployment_id, "the asset cache could not be purged on deploy");
    }
    // A job that is one server's part of a deployment to several servers
    // (RUN-025) moves its parent with it: the parent's status is read from
    // every part, so one server failing leaves the others' success in view.
    oxploy_infra::db::services::core::refresh_group_deployment(db, deployment_id).await?;
    Ok(())
}

/// Keep the `backup_execution` row of a `backup` job in step with the job
/// (P08.S01): its status, its error, how long it ran, and when.
///
/// [`backup::enqueue_backup`](crate::backup::enqueue_backup) writes the row
/// with the job, so every move the job makes from there reaches a row. A job
/// of another kind, one put on the queue without a row, and one queued before
/// the table existed move nothing: they have no row to update. The file and
/// its size come from the job's result, once it is kept
/// ([`record_result`]).
async fn sync_backup_execution<C: ConnectionTrait>(
    db: &C,
    row: &job::Model,
    to: JobStatus,
    error: Option<&str>,
) -> Result<(), QueueError> {
    if row.kind != JobKind::Backup {
        return Ok(());
    }
    let mut update = backup_execution::Entity::update_many()
        .col_expr(backup_execution::Column::Status, to.as_enum())
        .col_expr(backup_execution::Column::DurationMs, Expr::value(row.duration_ms))
        .filter(backup_execution::Column::JobId.eq(row.id.as_str()));
    if to == JobStatus::Running {
        update =
            update.col_expr(backup_execution::Column::StartedAt, Expr::current_timestamp().into());
    }
    if is_final(to) {
        update = update
            .col_expr(backup_execution::Column::FinishedAt, Expr::current_timestamp().into())
            .col_expr(backup_execution::Column::Error, Expr::value(error.map(str::to_owned)));
    }
    update.exec(db).await?;
    sync_volume_backup_execution(db, row, to, error).await
}

async fn sync_volume_backup_execution<C: ConnectionTrait>(
    db: &C,
    row: &job::Model,
    to: JobStatus,
    error: Option<&str>,
) -> Result<(), QueueError> {
    use volume_backup_execution::{Column, Entity};

    let mut update = Entity::update_many()
        .col_expr(Column::Status, to.as_enum())
        .col_expr(Column::DurationMs, Expr::value(row.duration_ms))
        .filter(Column::JobId.eq(row.id.as_str()));
    if to == JobStatus::Running {
        update = update.col_expr(Column::StartedAt, Expr::current_timestamp().into());
    }
    if is_final(to) {
        update = update
            .col_expr(Column::FinishedAt, Expr::current_timestamp().into())
            .col_expr(Column::Error, Expr::value(error.map(str::to_owned)));
    }
    update.exec(db).await?;
    Ok(())
}

/// Claim the next due job for `worker_id`, or return `None` if there is none.
///
/// The claim runs `SELECT ... FOR UPDATE SKIP LOCKED` on the queued rows that
/// are due, oldest first, inside a transaction that then moves that row to
/// `running`. A build job (`deploy`, `compose_deploy`) is claimable only when
/// active builds (`running` or `cancel_requested`) on its server are below the
/// server's effective `builds_concurrency` (falling back to the global default
/// in `web_server_settings`); jobs for servers already at capacity stay queued
/// while jobs for other servers can still be claimed in parallel.
///
/// The lock lasts until the transaction commits, a statement later. A row
/// another worker is claiming is locked, so it is skipped rather than waited
/// for, and it is `running` by the time the lock is gone. So no two workers
/// ever claim the same job, and concurrent build claims for the same server
/// serialize inside the short claim transaction so `builds_concurrency` is
/// never exceeded.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the transaction fails.
#[instrument(skip_all, fields(worker_id))]
pub async fn claim(
    db: &DatabaseConnection,
    worker_id: &str,
) -> Result<Option<job::Model>, QueueError> {
    loop {
        let tx = db.begin().await?;
        let next = job::Entity::find()
            .filter(job::Column::Status.eq(JobStatus::Queued))
            .filter(Expr::col(job::Column::RunAfter).lte(Expr::current_timestamp()))
            .filter(Expr::cust(concurrency::BUILD_CONCURRENCY_CLAIM_FILTER_SQL))
            .order_by_asc(job::Column::RunAfter)
            .order_by_asc(job::Column::CreatedAt)
            .order_by_asc(job::Column::Id)
            .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
            .one(&tx)
            .await?;
        let Some(next) = next else {
            tx.commit().await?;
            return Ok(None);
        };

        if concurrency::is_build_kind(next.kind) {
            lock_server_scope(&tx, CLAIM_LOCK_NAMESPACE, next.server_id.as_deref()).await?;
            let limit =
                concurrency::effective_builds_concurrency(&tx, next.server_id.as_deref()).await?;
            let active = count_active_builds(&tx, next.server_id.as_deref()).await?;
            if active >= u64::try_from(limit).unwrap_or(1) {
                tx.rollback().await?;
                continue;
            }
        }

        let claimed = move_to(
            &tx,
            &next.id,
            JobStatus::Queued,
            JobStatus::Running,
            Holder::Worker(worker_id),
            None,
        )
        .await?;
        tx.commit().await?;
        return Ok(Some(claimed));
    }
}

/// Refresh `heartbeat_at` on the job `worker_id` holds.
///
/// Returns `false`, and writes nothing, if the job is no longer running
/// under that worker.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the statement fails.
#[instrument(skip_all, fields(job_id, worker_id))]
pub async fn heartbeat(
    db: &DatabaseConnection,
    job_id: &str,
    worker_id: &str,
) -> Result<bool, QueueError> {
    let result = job::Entity::update_many()
        .col_expr(job::Column::HeartbeatAt, Expr::current_timestamp().into())
        .filter(job::Column::Id.eq(job_id))
        .filter(job::Column::Status.is_in([JobStatus::Running, JobStatus::CancelRequested]))
        .filter(job::Column::LockedBy.eq(worker_id))
        .exec(db)
        .await?;
    Ok(result.rows_affected == 1)
}

/// Keeps the heartbeat of one claimed job fresh until dropped.
///
/// Every `interval` it calls [`heartbeat`]. A failed write is retried at the
/// next tick. Once the job is no longer held by the worker it stops, because
/// there is nothing left to keep alive.
#[derive(Debug)]
pub struct Heartbeat {
    task: tokio::task::JoinHandle<()>,
    stop: tokio::sync::oneshot::Sender<()>,
}

impl Heartbeat {
    /// Start refreshing the job's heartbeat every `interval`. A zero
    /// `interval` means [`HEARTBEAT_INTERVAL`].
    #[must_use]
    pub fn start(
        db: DatabaseConnection,
        job_id: &str,
        worker_id: &str,
        interval: Duration,
    ) -> Self {
        let interval = if interval.is_zero() { HEARTBEAT_INTERVAL } else { interval };
        let job_id = job_id.to_owned();
        let worker_id = worker_id.to_owned();
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            loop {
                tokio::select! {
                    biased;
                    // Both arms are safe to drop; the write below is outside the select and
                    // always finishes.
                    _ = &mut stopped => break,
                    _ = tick.tick() => {}
                }
                match heartbeat(&db, &job_id, &worker_id).await {
                    Ok(true) => {}
                    Ok(false) => {
                        debug!(
                            job_id,
                            worker_id,
                            "the job is no longer held by this worker; its heartbeat stops"
                        );
                        break;
                    }
                    Err(e) => warn!(
                        job_id,
                        worker_id,
                        error = %e,
                        "the heartbeat could not be written; it is retried at the next tick"
                    ),
                }
            }
        });
        Self { task, stop }
    }
}

impl Heartbeat {
    /// Stop the refreshes and wait until the last write has ended.
    ///
    /// Dropping stops them too, but a write already in flight can land after
    /// the drop returns. The task is asked to stop, not aborted: an aborted
    /// write still runs in the database, at a time nothing can wait for.
    pub async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

/// What a handler produced: kept in `job.result` when the job ends `done`.
/// A handler that produces nothing returns `Value::Null`.
pub type JobOutput = serde_json::Value;

/// What a worker does with a job it claimed.
pub trait JobHandler: Send + Sync {
    /// Run the job. `Ok(output)` ends it as `done` and keeps `output` in
    /// `result`; an error ends it as `failed`, with the error's text in
    /// `error`.
    fn run(
        &self,
        db: &DatabaseConnection,
        job: &job::Model,
    ) -> impl Future<Output = JobResult<JobOutput>> + Send;

    /// [`run`](Self::run), with the [`CancelScope`] of the job, which is
    /// stopped when the job is asked to stop while it runs.
    ///
    /// A handler that can be stopped overrides this: it runs what it starts
    /// through the scope, and gives up with [`JobError::Cancelled`], which
    /// ends the job as `cancelled`. The default is a handler that cannot be
    /// stopped; it runs to the end and the job is `done` or `failed`.
    fn run_with_cancel<'a>(
        &'a self,
        db: &'a DatabaseConnection,
        job: &'a job::Model,
        cancel: &'a CancelScope,
    ) -> impl Future<Output = JobResult<JobOutput>> + Send {
        async move {
            let _ = cancel;
            self.run(db, job).await
        }
    }
}

/// Reads the row of one claimed job until the job is no longer the worker's
/// to run, and stops the job's [`CancelScope`] when it must not go on.
///
/// Every `interval` it reads `status`. `cancel_requested` stops the scope,
/// which kills the processes the job started through it, because the job was
/// asked to stop. `interrupted` stops it too: the job's heartbeat was found
/// stale while it still runs, so
/// [`recovery`](crate::recovery) is about to run it again, and the two runs
/// must not collide. A job in any other state is read no more: it has
/// finished, and its worker ends it from that state. A failed read is retried
/// at the next tick.
#[derive(Debug)]
pub struct CancelWatch {
    task: tokio::task::JoinHandle<()>,
}

impl CancelWatch {
    /// Start reading the job's row every `interval`. A zero `interval` means
    /// [`CANCEL_POLL_INTERVAL`].
    #[must_use]
    pub fn start(
        db: DatabaseConnection,
        job_id: &str,
        cancel: Arc<CancelScope>,
        interval: Duration,
    ) -> Self {
        let interval = if interval.is_zero() { CANCEL_POLL_INTERVAL } else { interval };
        let job_id = job_id.to_owned();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            loop {
                tick.tick().await;
                let status = match find_job(&db, &job_id).await {
                    Ok(Some(row)) => row.status,
                    Ok(None) => break,
                    Err(e) => {
                        warn!(
                            job_id,
                            error = %e,
                            "the job's status could not be read; it is read again at the next tick"
                        );
                        continue;
                    }
                };
                match status {
                    JobStatus::Running => {}
                    JobStatus::CancelRequested => {
                        info!(job_id, "the job was asked to stop; what it started is killed");
                        cancel.stop();
                        break;
                    }
                    JobStatus::Interrupted => {
                        info!(
                            job_id,
                            "the job was interrupted while it still ran; what it started is killed"
                        );
                        cancel.stop();
                        break;
                    }
                    JobStatus::Queued
                    | JobStatus::Done
                    | JobStatus::Failed
                    | JobStatus::Cancelled => {
                        break;
                    }
                }
            }
        });
        Self { task }
    }
}

impl Drop for CancelWatch {
    fn drop(&mut self) {
        // Cancelling between ticks or in the middle of a read is safe. The
        // read changes nothing, and a request that lands after the last one
        // leaves the job `cancel_requested` for `finish`, which ends it from
        // the state it is in then.
        self.task.abort();
    }
}

/// One worker. Its id must be unique among the workers that are running.
#[derive(Debug, Clone)]
pub struct Worker {
    db: DatabaseConnection,
    id: String,
    heartbeat_interval: Duration,
    cancel_poll_interval: Duration,
}

impl Worker {
    /// A worker named `id` that refreshes heartbeats every
    /// [`HEARTBEAT_INTERVAL`] and reads the job's row every
    /// [`CANCEL_POLL_INTERVAL`].
    #[must_use]
    pub fn new(db: DatabaseConnection, id: impl Into<String>) -> Self {
        Self {
            db,
            id: id.into(),
            heartbeat_interval: HEARTBEAT_INTERVAL,
            cancel_poll_interval: CANCEL_POLL_INTERVAL,
        }
    }

    /// Refresh heartbeats every `interval` instead of
    /// [`HEARTBEAT_INTERVAL`].
    #[must_use]
    pub fn with_heartbeat_interval(mut self, interval: Duration) -> Self {
        self.heartbeat_interval = interval;
        self
    }

    /// Read the row of a job it runs every `interval` instead of
    /// [`CANCEL_POLL_INTERVAL`].
    #[must_use]
    pub fn with_cancel_poll_interval(mut self, interval: Duration) -> Self {
        self.cancel_poll_interval = interval;
        self
    }

    /// How often this worker refreshes the heartbeat of a job it runs.
    #[must_use]
    pub fn heartbeat_interval(&self) -> Duration {
        self.heartbeat_interval
    }

    /// How often this worker reads the row of a job it runs.
    #[must_use]
    pub fn cancel_poll_interval(&self) -> Duration {
        self.cancel_poll_interval
    }

    /// Claim the next due job and run it.
    ///
    /// A [`Heartbeat`] runs for as long as the handler does, and a
    /// [`CancelWatch`] reads the job's row. When the row reads
    /// `cancel_requested`, the job's [`CancelScope`] is stopped: what the
    /// handler started through it is killed, and the handler ends the job.
    /// The job then ends as `done`, as `failed` with the error's text, or as
    /// `cancelled` when the handler gave up with [`JobError::Cancelled`] after
    /// the request. Either way, the directories the job registered with
    /// [`CancelScope::temp_dir`] are removed once its handler has returned,
    /// so a deploy that runs its course does not leave its clone under the
    /// temp dir. It returns the finished row, or `None` when no job was
    /// due.
    ///
    /// If this future is dropped before the handler finishes, the job stays
    /// `running` and its heartbeat stops with it, until
    /// [`recovery`](crate::recovery) finds the heartbeat stale.
    ///
    /// # Errors
    ///
    /// Returns the error of the claim or of the last status change.
    #[instrument(skip_all, fields(worker_id = %self.id))]
    pub async fn run_next<H: JobHandler>(
        &self,
        handler: &H,
    ) -> Result<Option<job::Model>, QueueError> {
        let ran = self.run_claimed(handler, std::future::pending()).await?;
        Ok(match ran {
            Some(Ran::Finished(row)) => Some(row),
            Some(Ran::Released(_)) | None => None,
        })
    }

    /// Claim the next due job and run it, unless `release` ends first.
    ///
    /// [`run_next`](Self::run_next), with one more way for a job to leave the
    /// worker. When `release` ends before the handler finishes, the handler's
    /// future is dropped, which kills every process the job started through
    /// its [`CancelScope`], and the job is let go: a job nobody asked to stop
    /// goes back to `queued`, to run again, and one that was asked to stop
    /// ends `cancelled`. Either way its [`CancelScope::cleanup`] has removed
    /// its temp directories first. It returns the row it let go, or `None`
    /// inside [`Ran::Released`] when the job had moved on by itself.
    ///
    /// # Errors
    ///
    /// Returns the error of the claim or of the last status change.
    #[instrument(skip_all, fields(worker_id = %self.id))]
    pub async fn run_next_releasable<H: JobHandler, F: Future<Output = ()>>(
        &self,
        handler: &H,
        release: F,
    ) -> Result<Option<Ran>, QueueError> {
        self.run_claimed(handler, release).await
    }

    async fn run_claimed<H: JobHandler>(
        &self,
        handler: &H,
        release: impl Future<Output = ()>,
    ) -> Result<Option<Ran>, QueueError> {
        let Some(claimed) = claim(&self.db, &self.id).await? else {
            return Ok(None);
        };
        let cancel = Arc::new(CancelScope::new());
        let heartbeat =
            Heartbeat::start(self.db.clone(), &claimed.id, &self.id, self.heartbeat_interval);
        let watch = CancelWatch::start(
            self.db.clone(),
            &claimed.id,
            Arc::clone(&cancel),
            self.cancel_poll_interval,
        );
        let run = AssertUnwindSafe(handler.run_with_cancel(&self.db, &claimed, &cancel))
            .catch_unwind()
            .map(|ran| {
                ran.unwrap_or_else(|payload| {
                    Err(JobError::Other(format!(
                        "the job crashed: {}",
                        crate::supervision::panic_text(payload.as_ref())
                    )))
                })
            });
        let outcome = tokio::select! {
            result = run => Ok(result),
            // Dropping the handler's future is what stops the job: the
            // processes it started through the scope die with the guards that
            // future drops, and the cleanup below removes its temp
            // directories.
            () = release => Err(LetGo),
        };
        drop(watch);
        if let Ok(result) = outcome {
            cancel.cleanup().await;
            drop(heartbeat);
            let ended = finish(&self.db, &claimed.id, &self.id, result).await?;
            return Ok(Some(Ran::Finished(ended)));
        }
        cancel.cleanup().await;
        drop(heartbeat);
        let released = let_go(&self.db, &claimed, &self.id).await?;
        Ok(Some(Ran::Released(released)))
    }
}

/// What a worker did with the job it claimed.
#[derive(Debug)]
pub enum Ran {
    /// The handler finished, and the job ended with it.
    Finished(job::Model),
    /// The worker let the job go before its handler finished. `None` when the
    /// job had moved on by itself: ended, interrupted or taken, there was
    /// nothing to let go of.
    Released(Option<job::Model>),
}

/// The marker of the `release` arm of the select in `Worker::run_claimed`.
struct LetGo;

/// Let go of a job whose handler will not finish under this worker.
///
/// A job nobody asked to stop goes back to `queued`, with its hold cleared, so
/// the next worker that claims it runs it again. One that was asked to stop
/// ends `cancelled`: what it started was killed, and there is no one left to
/// give up on its behalf. A job that is in any other state was ended, taken or
/// interrupted by someone else, and is left alone; `None` says so.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or the move fails.
async fn let_go(
    db: &DatabaseConnection,
    job: &job::Model,
    worker_id: &str,
) -> Result<Option<job::Model>, QueueError> {
    let Some(current) = find_job(db, &job.id).await? else {
        return Ok(None);
    };
    let (from, to) = match current.status {
        JobStatus::Running => (JobStatus::Running, JobStatus::Queued),
        JobStatus::CancelRequested => (JobStatus::CancelRequested, JobStatus::Cancelled),
        JobStatus::Queued
        | JobStatus::Done
        | JobStatus::Failed
        | JobStatus::Cancelled
        | JobStatus::Interrupted => return Ok(None),
    };
    match transition(db, &job.id, from, to, Holder::Worker(worker_id), None).await {
        Ok(row) => Ok(Some(row)),
        // It moved on between the read and the move.
        Err(QueueError::Conflict { .. } | QueueError::NotHolder { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// End a job its worker just ran.
///
/// The job may have been asked to stop while it ran, so it is ended from
/// the state it is in now. A handler that gave up on that request, with
/// [`JobError::Cancelled`], ends the job as `cancelled`; one that finished
/// anyway ends it `done` or `failed`. If the state changes again between the
/// read and the move, both are done again, up to five times. What the handler
/// produced is kept in `result` once the job is `done`.
///
/// A job that is `interrupted` or back in `queued` was taken from this worker
/// while its handler ran: its heartbeat was found stale, and
/// [`recovery`](crate::recovery) has it. It is returned as it is.
async fn finish(
    db: &DatabaseConnection,
    job_id: &str,
    worker_id: &str,
    result: JobResult<JobOutput>,
) -> Result<job::Model, QueueError> {
    let gave_up = matches!(result, Err(JobError::Cancelled));
    let skipped = matches!(result, Err(JobError::Skipped(_)));
    let (ended, error, output) = match result {
        Ok(output) => (JobStatus::Done, None, Some(output)),
        Err(e) => (JobStatus::Failed, Some(e.to_string()), None),
    };
    let mut retries_left = 5;
    loop {
        let current =
            find_job(db, job_id).await?.ok_or_else(|| QueueError::NotFound(job_id.to_owned()))?;
        if matches!(current.status, JobStatus::Interrupted | JobStatus::Queued) {
            return Ok(current);
        }
        if skipped && current.status == JobStatus::Running {
            match transition(
                db,
                job_id,
                current.status,
                JobStatus::CancelRequested,
                Holder::Worker(worker_id),
                error.as_deref(),
            )
            .await
            {
                Ok(_) | Err(QueueError::Conflict { .. }) if retries_left > 0 => {
                    retries_left -= 1;
                    continue;
                }
                outcome => return outcome,
            }
        }
        let to = if (gave_up || skipped) && current.status == JobStatus::CancelRequested {
            JobStatus::Cancelled
        } else {
            ended
        };
        let holder = Holder::Worker(worker_id);
        let kept = output.as_ref().filter(|output| to == JobStatus::Done && !output.is_null());
        let moved = match kept {
            Some(output) => end_with_result(db, job_id, current.status, holder, output).await,
            None => transition(db, job_id, current.status, to, holder, error.as_deref()).await,
        };
        match moved {
            Err(QueueError::Conflict { .. }) if retries_left > 0 => retries_left -= 1,
            outcome => return outcome,
        }
    }
}

async fn end_with_result(
    db: &DatabaseConnection,
    job_id: &str,
    from: JobStatus,
    holder: Holder<'_>,
    output: &JobOutput,
) -> Result<job::Model, QueueError> {
    let tx = db.begin().await?;
    let row = transition(&tx, job_id, from, JobStatus::Done, holder, None).await?;
    if let Err(e) = record_result(&tx, &row, output).await {
        tx.rollback().await?;
        transition(db, job_id, from, JobStatus::Done, holder, None).await?;
        return Err(e);
    }
    tx.commit().await?;
    Ok(row)
}

/// Keep what the handler produced on a job that ended `done`. The move that
/// ended it comes first, so a job asked to stop that ended `cancelled` keeps
/// no result.
///
/// A backup keeps on its `backup_execution` row the size and the key of the
/// file it uploaded, which its result names (P08.S01).
async fn record_result<C: ConnectionTrait>(
    db: &C,
    row: &job::Model,
    output: &JobOutput,
) -> Result<(), QueueError> {
    job::Entity::update_many()
        .col_expr(job::Column::Result, Expr::value(output.clone()))
        .filter(job::Column::Id.eq(row.id.as_str()))
        .filter(job::Column::Status.eq(JobStatus::Done))
        .exec(db)
        .await?;
    if row.kind == JobKind::Backup {
        let file = output.get("s3_key").and_then(serde_json::Value::as_str);
        let size = output.get("size_bytes").and_then(serde_json::Value::as_i64);
        let replica_destination_id = output
            .get("replica_destination_id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let replica_uploaded = output.get("replica_uploaded").and_then(serde_json::Value::as_bool);
        let replica_warning = output
            .get("replica_warning")
            .and_then(serde_json::Value::as_str)
            .filter(|msg| !msg.is_empty())
            .map(str::to_owned);
        volume_backup_execution::Entity::update_many()
            .col_expr(
                volume_backup_execution::Column::FileKey,
                Expr::value(file.filter(|key| !key.is_empty()).map(str::to_owned)),
            )
            .col_expr(volume_backup_execution::Column::SizeBytes, Expr::value(size))
            .filter(volume_backup_execution::Column::JobId.eq(row.id.as_str()))
            .exec(db)
            .await?;
        backup_execution::Entity::update_many()
            .col_expr(
                backup_execution::Column::FileKey,
                Expr::value(file.filter(|key| !key.is_empty()).map(str::to_owned)),
            )
            .col_expr(backup_execution::Column::SizeBytes, Expr::value(size))
            .col_expr(
                backup_execution::Column::ReplicaDestinationId,
                Expr::value(replica_destination_id),
            )
            .col_expr(backup_execution::Column::ReplicaUploaded, Expr::value(replica_uploaded))
            .col_expr(backup_execution::Column::ReplicaWarning, Expr::value(replica_warning))
            .filter(backup_execution::Column::JobId.eq(row.id.as_str()))
            .exec(db)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::items_after_statements)]
mod tests {
    use oxploy_test_support::skip_without_database;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::{Duration, Instant};

    use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
    use oxploy_infra::db::entities::job;
    use oxploy_test_support::db::create_test_db;
    use sea_orm::strum::IntoEnumIterator;
    use sea_orm::{
        ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QuerySelect, Statement,
        TransactionTrait,
    };
    use serde_json::{Value, json};
    use time::OffsetDateTime;

    use super::*;
    use crate::JobError;

    const WORKER_A: &str = "worker-a";
    const WORKER_B: &str = "worker-b";

    /// The legal moves of the job state machine. A row is the state a job is
    /// in and a column the state it moves to, both in the order of
    /// [`JobStatus`].
    const LEGAL: [[bool; 7]; 7] = [
        [false, true, false, false, false, true, false], // queued
        [true, false, true, true, true, false, true],    // running
        [false, false, false, true, true, true, true],   // cancel_requested
        [false; 7],                                      // done
        [false; 7],                                      // failed
        [false; 7],                                      // cancelled
        [true, false, false, false, true, false, false], // interrupted
    ];

    fn all_statuses() -> Vec<JobStatus> {
        JobStatus::iter().collect()
    }

    fn is_held(status: JobStatus) -> bool {
        matches!(status, JobStatus::Running | JobStatus::CancelRequested)
    }

    /// The holder a legal move needs: a claim is made by a worker, and so is
    /// every move that ends a job a worker holds.
    fn holder_for(from: JobStatus, to: JobStatus) -> Holder<'static> {
        if to == JobStatus::Running || is_held(from) {
            Holder::Worker(WORKER_A)
        } else {
            Holder::Anyone
        }
    }

    async fn test_db() -> DatabaseConnection {
        create_test_db().await
    }

    /// The error of a move that had to be refused.
    fn error_of(result: Result<job::Model, QueueError>, what: &str) -> QueueError {
        assert!(result.is_err(), "{what} was accepted");
        result.expect_err("just asserted to be an error")
    }

    /// Claims every due job as `worker`, and notes what it was given.
    async fn drain(db: &DatabaseConnection, worker: &str) -> Vec<String> {
        let mut claimed = Vec::new();
        while let Some(job) = claim(db, worker).await.expect("a claim succeeds") {
            assert_eq!(job.status, JobStatus::Running);
            assert_eq!(
                job.locked_by.as_deref(),
                Some(worker),
                "{worker} was given a job it does not hold"
            );
            assert_eq!(job.attempt, 1);
            claimed.push(job.id);
        }
        claimed
    }

    fn new_job() -> NewJob {
        NewJob::new(
            JobKind::Cleanup,
            json!({ "server_id": "srv-1", "prune_dangling": true, "min_age_hours": 24 }),
            Some("srv-1"),
            Actor::System,
        )
        .unwrap()
    }

    async fn enqueue_one(db: &DatabaseConnection) -> job::Model {
        enqueue(db, new_job()).await.unwrap()
    }

    async fn stored(db: &DatabaseConnection, job_id: &str) -> job::Model {
        find_job(db, job_id).await.unwrap().expect("the job row exists")
    }

    /// A fresh job brought to `status` through legal moves only.
    async fn job_in_state(db: &DatabaseConnection, status: JobStatus) -> job::Model {
        let job = enqueue_one(db).await;
        let id = job.id.clone();
        // The move a claim makes, on this job alone: `claim` itself takes the
        // oldest due job of the schema, which may be one an earlier call left.
        let start = transition(
            db,
            &id,
            JobStatus::Queued,
            JobStatus::Running,
            Holder::Worker(WORKER_A),
            None,
        );
        match status {
            JobStatus::Queued => job,
            JobStatus::Cancelled => {
                transition(db, &id, JobStatus::Queued, status, Holder::Anyone, None).await.unwrap()
            }
            JobStatus::Running => start.await.unwrap(),
            JobStatus::CancelRequested | JobStatus::Interrupted => {
                start.await.unwrap();
                transition(db, &id, JobStatus::Running, status, Holder::Anyone, None).await.unwrap()
            }
            JobStatus::Done | JobStatus::Failed => {
                start.await.unwrap();
                transition(db, &id, JobStatus::Running, status, Holder::Worker(WORKER_A), None)
                    .await
                    .unwrap()
            }
        }
    }

    /// Moves `run_after` of the job `offset_seconds` from now.
    async fn set_run_after(db: &DatabaseConnection, job_id: &str, offset_seconds: i64) {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            r#"UPDATE "job" SET "run_after" = now() + make_interval(secs => $1) WHERE "id" = $2"#,
            [offset_seconds.into(), job_id.into()],
        ))
        .await
        .unwrap();
    }

    /// The text of one enum column of the job, as Postgres stores it.
    async fn text_of(db: &DatabaseConnection, column: &str, job_id: &str) -> String {
        let row = db
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                &format!(r#"SELECT "{column}"::text AS "value" FROM "job" WHERE "id" = $1"#),
                [job_id.into()],
            ))
            .await
            .unwrap()
            .expect("the job row exists");
        row.try_get_by_index::<String>(0).unwrap()
    }

    /// What a handler saw.
    type Seen = Arc<StdMutex<Vec<(String, JobKind, Value)>>>;

    /// Answers `Ok` and notes the job it was given.
    #[derive(Debug, Default)]
    struct Succeeds {
        seen: Seen,
    }

    impl JobHandler for Succeeds {
        async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
            assert_eq!(stored(db, &job.id).await.status, JobStatus::Running);
            self.seen.lock().unwrap().push((job.id.clone(), job.kind, job.payload.clone()));
            Ok(JobOutput::Null)
        }
    }

    /// Answers with an error.
    #[derive(Debug, Default)]
    struct Fails;

    impl JobHandler for Fails {
        async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
            assert_eq!(stored(db, &job.id).await.status, JobStatus::Running);
            Err(JobError::Other("the image build exited with 1".to_owned()))
        }
    }

    /// Asks for its own job to be cancelled while running it, as a user's
    /// request landing mid-run would, then completes normally.
    #[derive(Debug, Default)]
    struct AskedToStop;

    impl JobHandler for AskedToStop {
        async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
            transition(
                db,
                &job.id,
                JobStatus::Running,
                JobStatus::CancelRequested,
                Holder::Anyone,
                None,
            )
            .await
            .unwrap();
            Ok(JobOutput::Null)
        }
    }

    /// Stays running until the job's heartbeat has changed `refreshes` times,
    /// or ten seconds pass, and reports what it saw.
    #[derive(Debug)]
    struct WatchesHeartbeat {
        refreshes: usize,
        seen: Arc<StdMutex<usize>>,
        took: Arc<StdMutex<Duration>>,
    }

    impl WatchesHeartbeat {
        fn new(refreshes: usize) -> (Self, Arc<StdMutex<usize>>, Arc<StdMutex<Duration>>) {
            let seen = Arc::new(StdMutex::new(0));
            let took = Arc::new(StdMutex::new(Duration::ZERO));
            let handler = Self { refreshes, seen: Arc::clone(&seen), took: Arc::clone(&took) };
            (handler, seen, took)
        }
    }

    impl JobHandler for WatchesHeartbeat {
        async fn run(&self, db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
            let started = Instant::now();
            let mut stamps = BTreeSet::from([job.heartbeat_at]);
            while stamps.len() <= self.refreshes && started.elapsed() < Duration::from_secs(10) {
                stamps.insert(stored(db, &job.id).await.heartbeat_at);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            *self.seen.lock().unwrap() = stamps.len() - 1;
            *self.took.lock().unwrap() = started.elapsed();
            Ok(JobOutput::Null)
        }
    }

    async fn age_heartbeat(db: &DatabaseConnection, job_id: &str) {
        db.execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            r#"UPDATE "job" SET "heartbeat_at" = now() - interval '1 hour' WHERE "id" = $1"#,
            [job_id.into()],
        ))
        .await
        .unwrap();
    }

    fn is_fresh(stamp: Option<OffsetDateTime>) -> bool {
        stamp.is_some_and(|at| (OffsetDateTime::now_utc() - at).abs() < time::Duration::seconds(5))
    }

    // ── enqueue ───────────────────────────────────────────────────────────

    #[tokio::test]
    async fn queue_enqueue_puts_a_queued_row_on_the_table() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;

        assert_eq!(job, stored(&db, &job.id).await, "enqueue returns the row as stored");
        assert_eq!(job.status, JobStatus::Queued);
        assert_eq!(job.kind, JobKind::Cleanup);
        assert_eq!(job.server_id.as_deref(), Some("srv-1"));
        assert_eq!(
            job.payload,
            json!({ "server_id": "srv-1", "prune_dangling": true, "min_age_hours": 24 })
        );
        assert_eq!(job.attempt, 0);
        assert_eq!(job.locked_by, None);
        assert_eq!(job.heartbeat_at, None);
        assert_eq!(job.started_at, None);
        assert_eq!(job.finished_at, None);
        assert_eq!(job.error, None);
        let now = OffsetDateTime::now_utc();
        assert!((job.run_after - now).abs() < time::Duration::seconds(5));
        assert!((job.created_at - now).abs() < time::Duration::seconds(5));

        let later = OffsetDateTime::now_utc() + time::Duration::hours(1);
        let delayed = enqueue(&db, new_job().run_after(later)).await.unwrap();
        assert!((delayed.run_after - later).abs() < time::Duration::milliseconds(1));

        let global =
            enqueue(&db, NewJob::new(JobKind::Backup, json!({}), Some(""), Actor::System).unwrap())
                .await
                .unwrap();
        assert_eq!(global.server_id, None, "an empty server id means none");
    }

    #[tokio::test]
    async fn queue_payload_is_kept_out_of_debug_output() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let new = NewJob::new(
            JobKind::Deploy,
            json!({ "git_token": "ghp_a_secret_token" }),
            None,
            Actor::System,
        )
        .unwrap();
        let printed = format!("{new:?}");
        assert!(!printed.contains("ghp_a_secret_token"), "{printed}");

        let job = enqueue(&db, new).await.unwrap();
        let printed = format!("{job:?}");
        assert!(!printed.contains("ghp_a_secret_token"), "{printed}");
        assert!(printed.contains(&job.id), "the id stays printable: {printed}");
        assert!(printed.contains("Deploy"), "the kind stays printable: {printed}");
    }

    // ── the state machine ─────────────────────────────────────────────────

    #[test]
    fn queue_transition_table_is_the_one_written_down() {
        let statuses = all_statuses();
        assert_eq!(
            statuses,
            [
                JobStatus::Queued,
                JobStatus::Running,
                JobStatus::CancelRequested,
                JobStatus::Done,
                JobStatus::Failed,
                JobStatus::Cancelled,
                JobStatus::Interrupted,
            ],
            "LEGAL is indexed in this order; a new status needs a row and a column there"
        );
        for (row, from) in statuses.iter().enumerate() {
            for (column, to) in statuses.iter().enumerate() {
                assert_eq!(is_legal_transition(*from, *to), LEGAL[row][column], "{from} -> {to}");
            }
        }
        let legal = LEGAL.iter().flatten().filter(|legal| **legal).count();
        assert_eq!(legal, 13);
        assert_eq!(LEGAL.len() * LEGAL[0].len() - legal, 36);
    }

    #[tokio::test]
    async fn queue_transition_illegal_moves_return_an_error_and_change_nothing() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let mut refused = 0;
        for from in all_statuses() {
            for to in all_statuses() {
                if is_legal_transition(from, to) {
                    continue;
                }
                let job = job_in_state(&db, from).await;
                let result = transition(
                    &db,
                    &job.id,
                    from,
                    to,
                    holder_for(from, to),
                    Some("must not be stored"),
                )
                .await;
                let err = error_of(result, &format!("{from} -> {to}"));
                assert!(
                    matches!(err, QueueError::IllegalTransition { from: f, to: t } if f == from && t == to),
                    "{from} -> {to}: {err}"
                );
                assert_eq!(stored(&db, &job.id).await, job, "{from} -> {to} changed the row");
                refused += 1;
            }
        }
        assert_eq!(refused, 36);
    }

    #[tokio::test]
    async fn queue_transition_legal_moves_persist_with_their_stamps() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let mut made = 0;
        for from in all_statuses() {
            for to in all_statuses() {
                if !is_legal_transition(from, to) {
                    continue;
                }
                let job = job_in_state(&db, from).await;
                let result =
                    transition(&db, &job.id, from, to, holder_for(from, to), Some("why")).await;
                assert!(result.is_ok(), "{from} -> {to} was refused: {:?}", result.as_ref().err());
                let moved = result.unwrap();
                let after = stored(&db, &job.id).await;
                assert_eq!(moved, after, "{from} -> {to}: the row returned is the row as stored");
                assert_eq!(after.status, to, "{from} -> {to}");
                assert_eq!(
                    after.error.as_deref(),
                    Some("why"),
                    "{from} -> {to}: a reason given is written"
                );
                match to {
                    JobStatus::Running => {
                        assert_eq!(after.locked_by.as_deref(), Some(WORKER_A));
                        assert_eq!(
                            after.attempt,
                            job.attempt + 1,
                            "{from} -> {to}: a claim is an attempt"
                        );
                        assert!(
                            after.started_at.is_some(),
                            "{from} -> {to}: started_at is stamped"
                        );
                        assert!(
                            after.heartbeat_at.is_some(),
                            "{from} -> {to}: the claim is a heartbeat"
                        );
                        assert_eq!(after.finished_at, None, "{from} -> {to}");
                    }
                    JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled => {
                        let finished =
                            after.finished_at.expect("finished_at is stamped at the end");
                        assert!(
                            after.started_at.is_none_or(|started| started <= finished),
                            "{from} -> {to}: it finished no earlier than it started"
                        );
                    }
                    JobStatus::Queued => {
                        assert_eq!(
                            after.locked_by, None,
                            "{from} -> {to}: a queued job is not held"
                        );
                        assert_eq!(
                            after.heartbeat_at, None,
                            "{from} -> {to}: a queued job has no heartbeat"
                        );
                    }
                    JobStatus::CancelRequested | JobStatus::Interrupted => {}
                }
                made += 1;
            }
        }
        assert_eq!(made, 13);
    }

    #[tokio::test]
    async fn queue_transition_conflicts_when_the_row_is_not_in_the_expected_state() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;

        let result = transition(
            &db,
            &job.id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker(WORKER_A),
            None,
        )
        .await;
        let err = error_of(result, "finishing a queued job as if it were running");
        assert!(
            matches!(err, QueueError::Conflict { ref job_id, expected: JobStatus::Running } if job_id == &job.id),
            "{err}"
        );
        assert_eq!(stored(&db, &job.id).await, job, "a refused move changes nothing");

        let missing = transition(
            &db,
            "no-such-job",
            JobStatus::Queued,
            JobStatus::Cancelled,
            Holder::Anyone,
            None,
        )
        .await
        .expect_err("no job has that id");
        assert!(
            matches!(missing, QueueError::NotFound(ref id) if id == "no-such-job"),
            "{missing}"
        );
    }

    #[tokio::test]
    async fn queue_transition_finds_the_row_by_the_state_the_caller_expects() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;

        // A caller that left a job queued comes back to cancel it, and the
        // job has moved on: nothing is rewritten.
        let moved_on = [
            JobStatus::Running,
            JobStatus::Done,
            JobStatus::Failed,
            JobStatus::Cancelled,
            JobStatus::Interrupted,
        ];
        for state in moved_on {
            let job = job_in_state(&db, state).await;
            let result = transition(
                &db,
                &job.id,
                JobStatus::Queued,
                JobStatus::Cancelled,
                Holder::Anyone,
                Some("too late"),
            )
            .await;
            let err = error_of(result, &format!("cancelling a {state} job as if it were queued"));
            assert!(
                matches!(err, QueueError::Conflict { ref job_id, expected: JobStatus::Queued } if job_id == &job.id),
                "{state}: {err}"
            );
            assert_eq!(stored(&db, &job.id).await, job, "a {state} job is left as it was");
        }

        // A worker whose claim says queued cannot start a job that was cancelled meanwhile.
        let cancelled = job_in_state(&db, JobStatus::Cancelled).await;
        let result = transition(
            &db,
            &cancelled.id,
            JobStatus::Queued,
            JobStatus::Running,
            Holder::Worker(WORKER_B),
            None,
        )
        .await;
        let err = error_of(result, "claiming a cancelled job");
        assert!(
            matches!(err, QueueError::Conflict { ref job_id, expected: JobStatus::Queued } if job_id == &cancelled.id),
            "{err}"
        );
        assert_eq!(stored(&db, &cancelled.id).await, cancelled);

        // The holder is held to what it expects too: a worker that believes
        // a stop was asked for cannot cancel a job that is only running.
        let running = job_in_state(&db, JobStatus::Running).await;
        let result = transition(
            &db,
            &running.id,
            JobStatus::CancelRequested,
            JobStatus::Cancelled,
            Holder::Worker(WORKER_A),
            None,
        )
        .await;
        let err = error_of(result, "cancelling a running job as if a stop had been asked for");
        assert!(
            matches!(err, QueueError::Conflict { ref job_id, expected: JobStatus::CancelRequested } if job_id == &running.id),
            "{err}"
        );
        assert_eq!(stored(&db, &running.id).await, running);
    }

    #[tokio::test]
    async fn queue_transition_out_of_a_held_state_needs_the_holder() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let first = enqueue_one(&db).await;
        claim(&db, WORKER_A).await.unwrap().expect("due");

        // Another worker cannot end the job, and it cannot be ended without naming one.
        for (holder, to) in [
            (Holder::Worker(WORKER_B), JobStatus::Done),
            (Holder::Worker(WORKER_B), JobStatus::Queued),
            (Holder::Anyone, JobStatus::Done),
            (Holder::Anyone, JobStatus::Failed),
            (Holder::Anyone, JobStatus::Queued),
        ] {
            let result = transition(&db, &first.id, JobStatus::Running, to, holder, None).await;
            let err = error_of(result, &format!("running -> {to} by {holder:?}"));
            assert!(
                matches!(err, QueueError::NotHolder { ref job_id, from: JobStatus::Running, to: t } if job_id == &first.id && t == to),
                "{to} by {holder:?}: {err}"
            );
        }
        let held = stored(&db, &first.id).await;
        assert_eq!((held.status, held.locked_by.as_deref()), (JobStatus::Running, Some(WORKER_A)));

        // Anyone may ask a running job to stop, or record that its worker died. It stays held.
        let asked = transition(
            &db,
            &first.id,
            JobStatus::Running,
            JobStatus::CancelRequested,
            Holder::Anyone,
            None,
        )
        .await
        .unwrap();
        assert_eq!(asked.status, JobStatus::CancelRequested);
        assert_eq!(asked.locked_by.as_deref(), Some(WORKER_A));
        let refused = transition(
            &db,
            &first.id,
            JobStatus::CancelRequested,
            JobStatus::Failed,
            Holder::Worker(WORKER_B),
            None,
        )
        .await;
        assert!(
            matches!(refused, Err(QueueError::NotHolder { .. })),
            "a job asked to stop is still held by its worker"
        );
        let interrupted = transition(
            &db,
            &first.id,
            JobStatus::CancelRequested,
            JobStatus::Interrupted,
            Holder::Anyone,
            None,
        )
        .await
        .unwrap();
        assert_eq!(interrupted.status, JobStatus::Interrupted);
        assert_eq!(
            interrupted.locked_by.as_deref(),
            Some(WORKER_A),
            "the row keeps the name of the worker that died"
        );
        let requeued = transition(
            &db,
            &first.id,
            JobStatus::Interrupted,
            JobStatus::Queued,
            Holder::Worker(WORKER_B),
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            (requeued.status, requeued.locked_by),
            (JobStatus::Queued, None),
            "a requeued job is not held"
        );

        // Only a worker may claim, and the holder ends the job it holds.
        let second = enqueue_one(&db).await;
        let err = error_of(
            transition(
                &db,
                &second.id,
                JobStatus::Queued,
                JobStatus::Running,
                Holder::Anyone,
                None,
            )
            .await,
            "claiming a job without a worker",
        );
        assert!(matches!(err, QueueError::NotHolder { .. }), "{err}");
        assert_eq!(stored(&db, &second.id).await, second, "an unclaimed job stays queued");

        let claimed = claim(&db, WORKER_A).await.unwrap().expect("due");
        assert_eq!(claimed.id, first.id, "the job put back is the oldest due one");
        let done = transition(
            &db,
            &first.id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker(WORKER_A),
            None,
        )
        .await
        .unwrap();
        assert_eq!(done.status, JobStatus::Done);
        assert_eq!(stored(&db, &second.id).await, second, "the queued job is untouched");
    }

    // ── claim ─────────────────────────────────────────────────────────────

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn queue_claim_two_workers_never_claim_the_same_job() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let mut expected = Vec::new();
        for _ in 0..40 {
            expected.push(enqueue_one(&db).await.id);
        }

        let (a, b) = tokio::join!(drain(&db, WORKER_A), drain(&db, WORKER_B));

        let mut claimed: Vec<_> = a.iter().chain(b.iter()).cloned().collect();
        let claims = claimed.len();
        claimed.sort();
        let unique = claimed.iter().collect::<BTreeSet<_>>().len();
        assert_eq!(unique, claims, "{claims} claims named {unique} jobs: a job was claimed twice");
        expected.sort();
        assert_eq!(claimed, expected, "every job is claimed exactly once");

        for id in &claimed {
            let row = stored(&db, id).await;
            assert!(row.locked_by.as_deref().is_some_and(|w| w == WORKER_A || w == WORKER_B));
            assert_eq!((row.status, row.attempt), (JobStatus::Running, 1));
        }
        assert_eq!(claim(&db, WORKER_A).await.unwrap(), None, "nothing is left to claim");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn queue_claim_skips_the_job_another_worker_is_locking() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let first = enqueue_one(&db).await;
        let second = enqueue_one(&db).await;

        // Another worker halfway through its claim of `first`: the row is
        // locked and that transaction has not committed.
        let stalled = db.begin().await.unwrap();
        job::Entity::find_by_id(first.id.clone())
            .lock_exclusive()
            .one(&stalled)
            .await
            .unwrap()
            .expect("the first job exists");

        let claimed = tokio::time::timeout(Duration::from_secs(5), claim(&db, WORKER_B))
            .await
            .expect("a claim must not wait for a row another worker has locked")
            .expect("a claim succeeds");
        assert_eq!(
            claimed.map(|job| (job.id, job.status)),
            Some((second.id.clone(), JobStatus::Running))
        );

        stalled.rollback().await.unwrap();
        assert_eq!(
            stored(&db, &first.id).await.status,
            JobStatus::Queued,
            "the stalled claim never committed"
        );
        let next = claim(&db, WORKER_B)
            .await
            .unwrap()
            .expect("the first job is claimable once it is free");
        assert_eq!(next.id, first.id);
    }

    #[tokio::test]
    async fn queue_claim_takes_the_oldest_due_job_and_leaves_the_rest() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let first = enqueue_one(&db).await;
        let second = enqueue_one(&db).await;
        let later = enqueue_one(&db).await;
        set_run_after(&db, &later.id, 3600).await;
        let cancelled = enqueue_one(&db).await;
        transition(
            &db,
            &cancelled.id,
            JobStatus::Queued,
            JobStatus::Cancelled,
            Holder::Anyone,
            None,
        )
        .await
        .unwrap();

        assert_eq!(claim(&db, WORKER_A).await.unwrap().map(|job| job.id), Some(first.id));
        assert_eq!(claim(&db, WORKER_A).await.unwrap().map(|job| job.id), Some(second.id));
        assert_eq!(
            claim(&db, WORKER_A).await.unwrap(),
            None,
            "a cancelled job and one that is not due are left alone"
        );

        set_run_after(&db, &later.id, -60).await;
        let fresh = enqueue_one(&db).await;
        assert_eq!(
            claim(&db, WORKER_A).await.unwrap().map(|job| job.id),
            Some(later.id),
            "the job that has waited longest goes first"
        );
        assert_eq!(claim(&db, WORKER_A).await.unwrap().map(|job| job.id), Some(fresh.id));
        assert_eq!(claim(&db, WORKER_A).await.unwrap(), None);
    }

    // ── per-server build concurrency and queue limit (P02.S02) ───────────

    /// A build job for `server_id` naming `deployment_id` in its payload.
    fn build_job(server_id: &str, deployment_id: &str) -> NewJob {
        NewJob::new(
            JobKind::Deploy,
            json!({ "application_id": "app-1", "deployment_id": deployment_id }),
            Some(server_id),
            Actor::System,
        )
        .unwrap()
    }

    /// A server row with the given per-server limits.
    async fn insert_server_row(db: &DatabaseConnection, id: &str, builds: i32, queue_limit: i32) {
        use oxploy_infra::db::entities::{enums, server};
        use sea_orm::ActiveModelTrait;
        let now = "2026-12-11T00:00:00Z";
        let mut active = server::ActiveModel {
            server_id: Set(id.to_owned()),
            name: Set(format!("server {id}")),
            ip_address: Set("127.0.0.1".to_owned()),
            port: Set(22),
            username: Set("root".to_owned()),
            app_name: Set(format!("oxploy-{id}")),
            enable_docker_cleanup: Set(false),
            created_at: Set(now.to_owned()),
            organization_id: Set("org-1".to_owned()),
            updated_at: Set(now.to_owned()),
            server_type: Set(enums::ServerTypeEnum::Deploy),
            command: Set(String::new()),
            metrics_config: Set(json!({})),
            builds_concurrency: Set(builds),
            deployment_queue_limit: Set(queue_limit),
            runtime_target: Set("swarm".to_owned()),
            proxy_type: Set("traefik".to_owned()),
            ..Default::default()
        };
        active.server_status = Set(enums::ServerStatus::Active);
        active.insert(db).await.unwrap();
    }

    /// Ends the job `id` held by `worker` as done.
    async fn finish_done(db: &DatabaseConnection, id: &str, worker: &str) {
        transition(db, id, JobStatus::Running, JobStatus::Done, Holder::Worker(worker), None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn queue_concurrency_one_build_per_server_claims_in_order() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        insert_server_row(&db, "srv-a", 1, 25).await;
        insert_server_row(&db, "srv-b", 1, 25).await;
        let a1 = enqueue(&db, build_job("srv-a", "d-a1")).await.unwrap();
        let a2 = enqueue(&db, build_job("srv-a", "d-a2")).await.unwrap();
        let a3 = enqueue(&db, build_job("srv-a", "d-a3")).await.unwrap();
        let b1 = enqueue(&db, build_job("srv-b", "d-b1")).await.unwrap();

        assert_eq!(
            claim(&db, WORKER_A).await.unwrap().map(|job| job.id),
            Some(a1.id.clone()),
            "the oldest build of srv-a goes first"
        );
        assert_eq!(
            claim(&db, WORKER_B).await.unwrap().map(|job| job.id),
            Some(b1.id.clone()),
            "srv-b builds in parallel while srv-a is at its limit"
        );
        assert_eq!(
            claim(&db, WORKER_B).await.unwrap(),
            None,
            "a2 and a3 wait: srv-a already runs one build"
        );

        finish_done(&db, &a1.id, WORKER_A).await;
        assert_eq!(
            claim(&db, WORKER_B).await.unwrap().map(|job| job.id),
            Some(a2.id.clone()),
            "the next srv-a build is claimed in order"
        );
        finish_done(&db, &a2.id, WORKER_B).await;
        assert_eq!(
            claim(&db, WORKER_A).await.unwrap().map(|job| job.id),
            Some(a3.id.clone()),
            "and then the third"
        );
        assert_eq!(stored(&db, &a3.id).await.status, JobStatus::Running);
    }

    #[tokio::test]
    async fn queue_enqueue_past_the_queue_limit_is_refused_queue_full() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        insert_server_row(&db, "srv-q", 1, 2).await;
        enqueue(&db, build_job("srv-q", "d-q1")).await.unwrap();
        enqueue(&db, build_job("srv-q", "d-q2")).await.unwrap();
        let refused = enqueue(&db, build_job("srv-q", "d-q3")).await;
        assert!(
            matches!(refused, Err(QueueError::QueueFull { limit: 2, .. })),
            "the third queued build is refused: {refused:?}"
        );
        // A non-build job neither counts nor is refused.
        let cleanup = NewJob::new(
            JobKind::Cleanup,
            json!({ "server_id": "srv-q", "prune_dangling": true, "min_age_hours": 24 }),
            Some("srv-q"),
            Actor::System,
        )
        .unwrap();
        enqueue(&db, cleanup).await.unwrap();
    }

    #[tokio::test]
    async fn queue_transition_moves_the_deployment_row_with_the_job() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &db,
            "JOB-013 sync".to_owned(),
            String::new(),
            Some("app-1".to_owned()),
            None,
        )
        .await
        .unwrap();
        let job = enqueue(&db, build_job("srv-a", &deployment.deployment_id)).await.unwrap();
        async fn status_of(db: &DatabaseConnection, id: &str) -> deployment::Model {
            deployment::Entity::find_by_id(id.to_owned())
                .one(db)
                .await
                .unwrap()
                .expect("the deployment row")
        }

        let claimed = claim(&db, WORKER_A).await.unwrap().expect("the job is claimed");
        assert_eq!(claimed.id, job.id);
        let row = status_of(&db, &deployment.deployment_id).await;
        assert_eq!(row.status, Some(DeploymentStatus::Running), "claiming moves the row");
        assert!(row.started_at.is_some(), "and stamps its start");

        finish_done(&db, &job.id, WORKER_A).await;
        let row = status_of(&db, &deployment.deployment_id).await;
        assert_eq!(row.status, Some(DeploymentStatus::Done), "finishing moves the row");
        assert!(row.finished_at.is_some(), "and stamps its end");

        // A failed job moves its row to error with the reason on it.
        let failed_row = oxploy_infra::db::services::core::create_deployment(
            &db,
            "JOB-013 sync failure".to_owned(),
            String::new(),
            Some("app-1".to_owned()),
            None,
        )
        .await
        .unwrap();
        let failed_job = enqueue(&db, build_job("srv-a", &failed_row.deployment_id)).await.unwrap();
        claim(&db, WORKER_A).await.unwrap().expect("the second job is claimed");
        transition(
            &db,
            &failed_job.id,
            JobStatus::Running,
            JobStatus::Failed,
            Holder::Worker(WORKER_A),
            Some("the build broke"),
        )
        .await
        .unwrap();
        let row = status_of(&db, &failed_row.deployment_id).await;
        assert_eq!(row.status, Some(DeploymentStatus::Error));
        assert_eq!(row.error_message.as_deref(), Some("the build broke"));
    }

    // ── heartbeat ─────────────────────────────────────────────────────────

    #[tokio::test]
    async fn queue_heartbeat_interval_is_ten_seconds() {
        if skip_without_database().await {
            return;
        }
        assert_eq!(HEARTBEAT_INTERVAL, Duration::from_secs(10));
        let worker = Worker::new(test_db().await, WORKER_A);
        assert_eq!(
            worker.heartbeat_interval(),
            HEARTBEAT_INTERVAL,
            "a worker refreshes every ten seconds by default"
        );
        let quick = Worker::new(test_db().await, WORKER_A)
            .with_heartbeat_interval(Duration::from_millis(20));
        assert_eq!(quick.heartbeat_interval(), Duration::from_millis(20));
    }

    #[tokio::test]
    async fn queue_heartbeat_is_refused_for_a_worker_that_does_not_hold_the_job() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let claimed = claim(&db, WORKER_A).await.unwrap().unwrap();
        assert_eq!(claimed.heartbeat_at, claimed.started_at, "the claim is the first heartbeat");

        assert!(
            !heartbeat(&db, &job.id, WORKER_B).await.unwrap(),
            "another worker's heartbeat is refused"
        );
        assert_eq!(stored(&db, &job.id).await, claimed, "a refused heartbeat moves nothing");

        age_heartbeat(&db, &job.id).await;
        assert!(!is_fresh(stored(&db, &job.id).await.heartbeat_at), "sanity: the heartbeat is old");
        assert!(heartbeat(&db, &job.id, WORKER_A).await.unwrap(), "the holder refreshes it");
        let beat = stored(&db, &job.id).await;
        assert!(
            is_fresh(beat.heartbeat_at),
            "the heartbeat is young again: {:?}",
            beat.heartbeat_at
        );
        assert_eq!((beat.status, beat.locked_by.as_deref()), (JobStatus::Running, Some(WORKER_A)));

        transition(
            &db,
            &job.id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker(WORKER_A),
            None,
        )
        .await
        .unwrap();
        let done = stored(&db, &job.id).await;
        assert!(
            !heartbeat(&db, &job.id, WORKER_A).await.unwrap(),
            "a finished job has no heartbeat to refresh"
        );
        assert_eq!(stored(&db, &job.id).await, done);
        assert!(!heartbeat(&db, "no-such-job", WORKER_A).await.unwrap());
    }

    #[tokio::test]
    async fn queue_worker_heartbeats_while_a_job_runs() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let (handler, seen, took) = WatchesHeartbeat::new(3);
        let worker =
            Worker::new(db.clone(), WORKER_A).with_heartbeat_interval(Duration::from_millis(20));

        let done = worker.run_next(&handler).await.unwrap().expect("the job was due");

        assert_eq!(
            *seen.lock().unwrap(),
            3,
            "the heartbeat did not change three times in {:?}",
            took.lock().unwrap()
        );
        assert!(
            *took.lock().unwrap() < Duration::from_secs(2),
            "the refreshes were slow: {:?}",
            took.lock().unwrap()
        );
        assert_eq!(done.status, JobStatus::Done);

        // The heartbeat ends with the job: the row does not move afterwards.
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            stored(&db, &job.id).await,
            done,
            "the heartbeat kept running after the job ended"
        );
    }

    #[tokio::test]
    async fn queue_heartbeat_task_refreshes_until_dropped() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        claim(&db, WORKER_A).await.unwrap().expect("due");

        let beat = Heartbeat::start(db.clone(), &job.id, WORKER_A, Duration::from_millis(20));
        let mut stamps = BTreeSet::new();
        let started = Instant::now();
        while stamps.len() < 3 && started.elapsed() < Duration::from_secs(10) {
            stamps.insert(stored(&db, &job.id).await.heartbeat_at);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        beat.stop().await;
        assert_eq!(
            stamps.len(),
            3,
            "the heartbeat changed {} times in {:?}",
            stamps.len(),
            started.elapsed()
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the refreshes were slow: {:?}",
            started.elapsed()
        );

        let last = stored(&db, &job.id).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(stored(&db, &job.id).await, last, "a dropped heartbeat kept refreshing");
    }

    #[tokio::test]
    async fn queue_heartbeat_stop_waits_for_the_write_in_flight() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        claim(&db, WORKER_A).await.unwrap().expect("due");
        let holder = db.begin().await.unwrap();
        holder
            .execute(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                r#"SELECT 1 FROM "job" WHERE "id" = $1 FOR UPDATE"#,
                [job.id.clone().into()],
            ))
            .await
            .unwrap();

        let beat = Heartbeat::start(db.clone(), &job.id, WORKER_A, Duration::from_millis(10));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut stopping = Box::pin(beat.stop());
        assert!(
            tokio::time::timeout(Duration::from_millis(300), &mut stopping).await.is_err(),
            "the heartbeat reported it had stopped while its write was still running"
        );
        holder.commit().await.unwrap();
        stopping.await;

        let last = stored(&db, &job.id).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(stored(&db, &job.id).await, last, "the heartbeat wrote after it stopped");
    }

    #[derive(Debug)]
    struct Answers(Value);

    impl JobHandler for Answers {
        async fn run(&self, _db: &DatabaseConnection, _job: &job::Model) -> JobResult<JobOutput> {
            tokio::task::yield_now().await;
            Ok(self.0.clone())
        }
    }

    #[tokio::test]
    async fn queue_a_job_is_never_seen_done_without_its_result() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        db.execute_unprepared(
            r#"CREATE FUNCTION slow_result() RETURNS trigger LANGUAGE plpgsql AS $$
               BEGIN
                 IF NEW."result" IS NOT NULL THEN PERFORM pg_sleep(1); END IF;
                 RETURN NEW;
               END $$;
               CREATE TRIGGER slow_result BEFORE UPDATE ON "job"
               FOR EACH ROW EXECUTE FUNCTION slow_result();"#,
        )
        .await
        .unwrap();
        let job = enqueue_one(&db).await;
        let worker = Worker::new(db.clone(), WORKER_A);
        let answers = Answers(json!({"image": "app:1"}));

        let (ran, seen) = tokio::join!(worker.run_next(&answers), async {
            loop {
                let row = stored(&db, &job.id).await;
                if row.status == JobStatus::Done {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });

        ran.unwrap().expect("due");
        assert_eq!(seen.result, Some(json!({"image": "app:1"})));
    }

    #[tokio::test]
    async fn queue_a_result_that_cannot_be_stored_still_ends_the_job() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let worker = Worker::new(db.clone(), WORKER_A);

        let _ = worker.run_next(&Answers(json!({"text": "\u{0}"}))).await;

        assert_eq!(stored(&db, &job.id).await.status, JobStatus::Done);
    }

    #[derive(Debug)]
    struct Panics;

    impl JobHandler for Panics {
        async fn run(&self, _db: &DatabaseConnection, job: &job::Model) -> JobResult<JobOutput> {
            tokio::task::yield_now().await;
            assert_eq!(job.id, "", "the handler broke");
            Ok(JobOutput::Null)
        }
    }

    #[tokio::test]
    async fn queue_worker_fails_a_job_whose_handler_panics_and_keeps_running() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let first = enqueue_one(&db).await;
        let worker = Worker::new(db.clone(), WORKER_A);

        let ended = worker.run_next(&Panics).await.unwrap().expect("due");

        assert_eq!(ended.id, first.id);
        assert_eq!(ended.status, JobStatus::Failed);
        let reason = ended.error.unwrap_or_default();
        assert!(reason.contains("the job crashed: "), "{reason}");
        assert!(reason.contains("the handler broke"), "{reason}");
        let second = enqueue_one(&db).await;
        let next = worker.run_next(&Fails).await.unwrap().expect("due");
        assert_eq!(next.id, second.id);
    }

    // ── the worker ────────────────────────────────────────────────────────

    #[tokio::test]
    async fn queue_worker_runs_a_claimed_job_to_done() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let handler = Succeeds::default();
        let worker = Worker::new(db.clone(), WORKER_A);

        let done = worker.run_next(&handler).await.unwrap().expect("the job was due");

        assert_eq!(
            handler.seen.lock().unwrap().as_slice(),
            [(job.id.clone(), JobKind::Cleanup, job.payload.clone())]
        );
        assert_eq!(done.status, JobStatus::Done);
        assert_eq!(done.locked_by.as_deref(), Some(WORKER_A));
        assert_eq!((done.attempt, done.error.clone()), (1, None));
        let started = done.started_at.expect("started_at is stamped at the claim");
        let finished = done.finished_at.expect("finished_at is stamped at the end");
        assert!(started <= finished);
        assert_eq!(stored(&db, &job.id).await, done);

        assert_eq!(worker.run_next(&handler).await.unwrap(), None, "nothing else is due");
        assert_eq!(handler.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn queue_worker_fails_the_job_and_keeps_the_reason() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let worker = Worker::new(db.clone(), WORKER_A);

        let failed = worker.run_next(&Fails).await.unwrap().expect("the job was due");

        assert_eq!(failed.status, JobStatus::Failed);
        assert_eq!(failed.error.as_deref(), Some("the image build exited with 1"));
        assert_eq!(failed.locked_by.as_deref(), Some(WORKER_A));
        assert!(failed.finished_at.is_some());
        assert_eq!(stored(&db, &job.id).await, failed);
    }

    #[tokio::test]
    async fn queue_worker_finishes_from_the_state_the_job_is_in_now() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let worker = Worker::new(db.clone(), WORKER_A);

        let done = worker.run_next(&AskedToStop).await.unwrap().expect("the job was due");

        assert_eq!(
            done.status,
            JobStatus::Done,
            "a job that completes after a cancel request is done, not left asking"
        );
        assert_eq!(stored(&db, &job.id).await, done);
    }

    #[tokio::test]
    async fn queue_released_job_is_claimable_again_and_counts_a_second_attempt() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        let job = enqueue_one(&db).await;
        let first = claim(&db, WORKER_A).await.unwrap().unwrap();
        assert_eq!(first.attempt, 1);

        // A worker that lets go of a job puts it back on the queue.
        let released = transition(
            &db,
            &job.id,
            JobStatus::Running,
            JobStatus::Queued,
            Holder::Worker(WORKER_A),
            None,
        )
        .await
        .unwrap();
        assert_eq!(released.status, JobStatus::Queued);
        assert_eq!(released.locked_by, None, "a released job is not held");
        assert_eq!(released.heartbeat_at, None, "a released job has no heartbeat");
        let refused = transition(
            &db,
            &job.id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker(WORKER_A),
            None,
        )
        .await;
        assert!(
            matches!(refused, Err(QueueError::Conflict { .. })),
            "a released job can no longer be finished by the worker that held it"
        );

        let second = claim(&db, WORKER_B).await.unwrap().expect("a released job is due again");
        assert_eq!((second.status, second.attempt), (JobStatus::Running, 2));
        assert_eq!(second.locked_by.as_deref(), Some(WORKER_B));
        assert!(
            second.started_at > first.started_at,
            "started_at belongs to the latest attempt: {:?} then {:?}",
            first.started_at,
            second.started_at
        );
        let refused = transition(
            &db,
            &job.id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker(WORKER_A),
            None,
        )
        .await;
        assert!(
            matches!(refused, Err(QueueError::NotHolder { .. })),
            "the worker of the first attempt cannot end the second"
        );
    }

    #[tokio::test]
    async fn queue_every_kind_and_status_is_stored_under_its_lowercase_name() {
        if skip_without_database().await {
            return;
        }
        let db = test_db().await;
        for kind in JobKind::iter() {
            let job = enqueue(&db, NewJob::new(kind, json!({}), None, Actor::System).unwrap())
                .await
                .unwrap();
            assert_eq!(stored(&db, &job.id).await.kind, kind);
            let json_name = serde_json::to_value(kind).unwrap().as_str().unwrap().to_owned();
            assert_eq!(
                text_of(&db, "kind", &job.id).await,
                json_name,
                "the name in the database is the name in JSON"
            );
            assert_eq!(kind.to_string(), json_name, "Display");
        }
        for status in all_statuses() {
            let job = job_in_state(&db, status).await;
            assert_eq!(text_of(&db, "status", &job.id).await, status.to_string(), "Display");
            assert_eq!(serde_json::to_value(status).unwrap(), json!(status.to_string()), "JSON");
        }
    }

    // ── one writer of the status ──────────────────────────────────────────

    /// Every `.rs` file under `core/crates`.
    fn crate_sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "target") {
                    crate_sources(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    /// The text without any whitespace, so the guard does not depend on formatting.
    fn squashed(text: &str) -> String {
        text.split(|c: char| c.is_whitespace()).filter(|part| !part.is_empty()).collect()
    }

    fn sql_view(source: &str) -> String {
        let mut view = String::with_capacity(source.len());
        let mut space = false;
        let mut put = |c: Option<char>| {
            if let Some(c) = c {
                if space && !view.is_empty() {
                    view.push(' ');
                }
                view.push(c);
                space = false;
            } else {
                space = true;
            }
        };
        let mut chars = source.chars();
        while let Some(mut c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => c = '"',
                    Some('n' | 'r' | 't') => c = ' ',
                    Some(next) if next.is_whitespace() => c = ' ',
                    Some(next) => {
                        put(Some('\\'));
                        c = next;
                    }
                    None => {}
                }
            }
            if c.is_whitespace() {
                put(None);
            } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '$') {
                put(Some(c.to_ascii_lowercase()));
            } else {
                put(None);
                put(Some(c));
                put(None);
            }
        }
        view
    }

    fn after_schema<'a>(tokens: &'a [&'a str]) -> &'a [&'a str] {
        let dot = if tokens.first() == Some(&"\"") { 3 } else { 1 };
        if tokens.get(dot) == Some(&".") { &tokens[dot + 1..] } else { tokens }
    }

    fn after_name<'a>(tokens: &'a [&'a str], name: &str) -> Option<&'a [&'a str]> {
        if tokens.first() == Some(&name) {
            Some(&tokens[1..])
        } else if tokens.starts_with(&["\"", name, "\""]) {
            Some(&tokens[3..])
        } else {
            None
        }
    }

    fn after_any_name<'a>(tokens: &'a [&'a str]) -> Option<&'a [&'a str]> {
        match *tokens.first()? {
            "\"" => (tokens.get(2) == Some(&"\"")).then_some(&tokens[3..]),
            _ => Some(&tokens[1..]),
        }
    }

    fn job_table_head(tokens: &[&str]) -> Option<String> {
        let (verb, rest) = tokens.split_first()?;
        let rest = match *verb {
            "update" => rest,
            "insert" => rest.strip_prefix(&["into"])?,
            _ => return None,
        };
        let rest = rest.strip_prefix(&["only"]).unwrap_or(rest);
        let rest = after_name(after_schema(rest), "job")?;
        let rest = if *verb == "update" {
            let rest = rest.strip_prefix(&["as"]).unwrap_or(rest);
            let rest = if rest.first() == Some(&"set") { rest } else { after_any_name(rest)? };
            rest.strip_prefix(&["set"])?
        } else {
            rest
        };
        Some(head_text(&tokens[..tokens.len() - rest.len()]))
    }

    fn head_text(tokens: &[&str]) -> String {
        let mut head = String::new();
        let mut quoted = false;
        for (at, token) in tokens.iter().copied().enumerate() {
            if at > 0 {
                let at_quote = (tokens[at - 1] == "\"" || token == "\"") && quoted;
                let at_dot = tokens[at - 1] == "." || token == ".";
                if !(at_quote || at_dot) {
                    head.push(' ');
                }
            }
            quoted ^= token == "\"";
            head.push_str(token);
        }
        head
    }

    fn raw_job_writes(source: &str) -> Vec<String> {
        let view = sql_view(source);
        let tokens: Vec<&str> = view.split(' ').filter(|token| !token.is_empty()).collect();
        (0..tokens.len()).filter_map(|at| job_table_head(&tokens[at..])).collect()
    }

    fn production_code_of(source: &str) -> Result<&str, &'static str> {
        let no_module = "queue.rs has no `#[cfg(test)]` module";
        let (production, tests) = source
            .strip_prefix("#[cfg(test)]\n")
            .map(|tests| ("", tests))
            .or_else(|| source.split_once("\n#[cfg(test)]\n"))
            .ok_or(no_module)?;
        let lines: Vec<&str> = tests.lines().filter(|line| !line.trim().is_empty()).collect();
        let (last, body) = lines.split_last().ok_or(no_module)?;
        let one_module = *last == "}"
            && body
                .iter()
                .all(|line| line.starts_with([' ', '\t', '#']) || line.starts_with("mod "));
        if one_module {
            Ok(production)
        } else {
            Err(
                "queue.rs: its `#[cfg(test)]` module is not the file's last item, or holds a line that starts at column 0",
            )
        }
    }

    fn job_table_write(text: &str) -> Option<String> {
        let identifiers = squashed(text);
        let needles = [
            concat!("job::Active", "Model"),
            concat!("job::Entity::up", "date"),
            concat!("job::Entity::in", "sert"),
            concat!("Set(Job", "Status::"),
        ];
        for needle in needles {
            if identifiers.contains(needle) {
                return Some(format!(
                    "writes job rows itself (`{needle}`); create them with `queue::enqueue` and change their status with `queue::transition`"
                ));
            }
        }
        let head = raw_job_writes(text).into_iter().next()?;
        Some(format!(
            "updates the job table with raw SQL (`{head}`), in code or in a comment; change a status with `queue::transition`"
        ))
    }

    const NO_HEADS: [String; 0] = [];

    #[test]
    fn queue_guard_sees_a_raw_update_of_the_job_table() {
        assert_eq!(
            raw_job_writes(r#"UPDATE "job" SET "status" = 'running'"#),
            ["update \"job\" set"]
        );
        assert_eq!(raw_job_writes("update job\nset status = 'x'"), ["update job set"]);
        assert_eq!(raw_job_writes(r#"UPDATE "job_status" SET x = 1"#), NO_HEADS);
        assert_eq!(raw_job_writes("update job_status set x = 1"), NO_HEADS);
        assert_eq!(raw_job_writes(r#"UPDATE "deployment" SET "status" = 'done'"#), NO_HEADS);
        assert_eq!(raw_job_writes("let updated = job.status;"), NO_HEADS);
    }

    const RAW_SQL_AGAINST_JOB: [(&str, &str); 12] = [
        (
            r##"Statement::from_sql_and_values(DatabaseBackend::Postgres, r#"UPDATE "job" SET "status" = 'running' WHERE "id" = $1"#, [job_id.into()])"##,
            "update \"job\" set",
        ),
        (
            r##"db.execute(Statement::from_string(Postgres, "UPDATE \"job\" SET \"status\" = 'running' \
                WHERE \"id\" = $1"))"##,
            "update \"job\" set",
        ),
        (
            r#"sqlx::query("update job\nset status = $1 where id = $2").execute(&db)"#,
            "update job set",
        ),
        (r##"r#"UPDATE"job"SET"status"=$1 WHERE "id" = $2"#"##, "update \"job\" set"),
        (
            r##"r#"UPDATE ONLY public."job" AS j SET "status" = $1 WHERE j.id = x.id"#"##,
            "update only public.\"job\" as j set",
        ),
        (
            r##"r#"INSERT INTO "job" ("id", "kind", "status") VALUES ($1, $2, 'running')"#"##,
            "insert into \"job\"",
        ),
        (
            r##"r#"WITH due AS (SELECT "id" FROM "job" WHERE "status" = 'queued' LIMIT 1) UPDATE "job" SET "status" = 'running' WHERE "id" = (SELECT "id" FROM due)"#"##,
            "update \"job\" set",
        ),
        (
            r#"db.execute(Statement::from_string(Postgres, "UPDATE \
                \"job\" SET \"status\" = $1"))"#,
            "update \"job\" set",
        ),
        (r##"r#"UPDATE "job" AS "j" SET "status" = $1"#"##, "update \"job\" as \"j\" set"),
        (
            "// Nothing here may run UPDATE \"job\" SET \"status\" = 'running' itself\nfn nothing() {}",
            "update \"job\" set",
        ),
        (
            r#"db.execute_unprepared(r#"SELECT 1;UPDATE "job" SET "status" = $1")"#,
            "update \"job\" set",
        ),
        (
            "/// Nothing here may run `UPDATE \"job\" SET \"status\" = 'running'` itself",
            "update \"job\" set",
        ),
    ];

    const NOT_RAW_SQL_AGAINST_JOB: [&str; 10] = [
        r##"r#"UPDATE "job_status" SET "x" = 1 WHERE "id" = $1"#"##,
        r##"r#"UPDATE job_status SET x = 1"#"##,
        r##"r#"UPDATE jobs SET "status" = $1"#"##,
        r##"r#"UPDATE \"deployment\" SET \"status\" = 'done'"#"##,
        r##"r#"INSERT INTO "job_log" ("status") VALUES ('running')"#"##,
        r#"job::Entity::find().filter(job::Column::Status.eq(JobStatus::Queued)).lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)"#,
        r##"r#"SELECT "job"."id" FROM "job" FOR UPDATE SKIP LOCKED"#"##,
        r##"r#"DELETE FROM "job" WHERE "status" = 'done'"#"##,
        "let updated = job.status;",
        r##"// The worker updates job rows once their status is set up"##,
    ];

    #[test]
    fn queue_guard_reads_raw_sql_as_a_rust_file_carries_it() {
        let mut unread = Vec::new();
        for (source, head) in RAW_SQL_AGAINST_JOB {
            let seen = raw_job_writes(source);
            if seen != [head] {
                unread.push(format!("{source}\n    seen {seen:?}, wanted [`{head}`]"));
            }
        }
        assert!(
            unread.is_empty(),
            "raw SQL against `job` that the guard does not read:\n{}",
            unread.join("\n")
        );

        for (source, head) in RAW_SQL_AGAINST_JOB {
            assert_eq!(
                job_table_write(source),
                Some(format!(
                    "updates the job table with raw SQL (`{head}`), in code or in a comment; change a status with `queue::transition`"
                )),
                "{source}"
            );
        }

        let twice = r##"r#"UPDATE "job" SET "status" = 'running'; UPDATE "job" SET "finished_at" = now()"#"##;
        assert_eq!(raw_job_writes(twice), ["update \"job\" set", "update \"job\" set"]);
    }

    #[test]
    fn queue_guard_names_no_look_alike_as_raw_sql() {
        for source in NOT_RAW_SQL_AGAINST_JOB {
            assert_eq!(raw_job_writes(source), NO_HEADS, "{source}");
            assert_eq!(job_table_write(source), None, "{source}");
        }
    }

    #[test]
    fn queue_guard_judges_the_queue_by_its_production_code() {
        let tests_age_a_stamp = concat!(
            "pub fn claim() {}\n\n#[cfg(test)]\nmod tests {\n",
            "    const AGED: &str = r#\"UPDATE \"job\" SET \"heartbeat_at\" = now()\"#;\n}\n"
        );
        assert_eq!(raw_job_writes(tests_age_a_stamp), ["update \"job\" set"]);
        assert_eq!(production_code_of(tests_age_a_stamp), Ok("pub fn claim() {}\n"));
        assert_eq!(raw_job_writes(production_code_of(tests_age_a_stamp).unwrap()), NO_HEADS);

        let production_writes = tests_age_a_stamp.replacen(
            "pub fn claim() {}",
            "pub fn claim() { let _ = r#\"UPDATE \"job\" SET \"status\" = 'running'\"#; }",
            1,
        );
        assert_eq!(
            raw_job_writes(production_code_of(&production_writes).unwrap()),
            ["update \"job\" set"]
        );

        assert_eq!(
            production_code_of("pub fn claim() {}\n"),
            Err("queue.rs has no `#[cfg(test)]` module")
        );
        let late = concat!(
            "#[cfg(test)]\nmod tests {\n",
            "    const AGED: &str = r#\"UPDATE \"job\" SET \"heartbeat_at\" = now()\"#;\n",
            "}\n\npub fn late() {}\n"
        );
        let line_at_column_zero = concat!(
            "#[cfg(test)]\nmod tests {\n",
            "    const AGED: &str = r#\"UPDATE\n\"job\" SET \"heartbeat_at\" = now()\"#;\n",
            "}\n"
        );
        let not_one_module: Result<&str, &str> = Err(
            "queue.rs: its `#[cfg(test)]` module is not the file's last item, or holds a line that starts at column 0",
        );
        assert_eq!(production_code_of(late), not_one_module);
        assert_eq!(production_code_of(line_at_column_zero), not_one_module);
    }

    #[test]
    fn queue_status_is_written_by_the_transition_function_alone() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let queue_file = crates.join("oxploy-jobs").join("src").join("queue.rs");

        let queue_source = std::fs::read_to_string(&queue_file).unwrap();
        let queue_text = squashed(&queue_source);
        let status_write = concat!(".col_expr(job::Column::", "Status,");
        let writes = queue_text.matches(status_write).count();
        assert_eq!(
            writes, 1,
            "`queue.rs` writes the status column in {writes} places; there must be one, the transition function"
        );
        assert!(
            !queue_text.contains(concat!("status:Set", "(")),
            "`queue.rs` builds a job row with a status; enqueue leaves it to the column's default"
        );
        assert!(
            !queue_text.contains(concat!(".status=Set", "(")),
            "`queue.rs` sets a status through an ActiveModel"
        );
        let heads = raw_job_writes(production_code_of(&queue_source).unwrap());
        assert_eq!(heads, NO_HEADS, "`queue.rs` updates the job table with raw SQL");

        let mut sources = Vec::new();
        crate_sources(crates, &mut sources);
        assert!(sources.len() > 300, "the scan found {} files under core/crates", sources.len());
        let mut scanned = 0;
        let mut offenders = Vec::new();
        for path in &sources {
            if path == &queue_file {
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            if let Some(what) = job_table_write(&text) {
                offenders.push(format!(
                    "{} {what}",
                    path.strip_prefix(crates).unwrap_or(path).display()
                ));
            }
            scanned += 1;
        }
        assert_eq!(scanned + 1, sources.len(), "the scan covered every file but the queue itself");
        assert!(
            offenders.is_empty(),
            "other files write the job table themselves:\n{}",
            offenders.join("\n")
        );
    }
}
