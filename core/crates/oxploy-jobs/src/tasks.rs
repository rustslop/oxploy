//! The task history: every long action, as the `job` table holds it
//! (JOB-017, P02.S08).
//!
//! A task is a [`job::Model`] in any state: waiting, running or finished.
//! [`Task`] is one as the API shows it, with who started it, what it acts
//! on, how long workers ran it and how it ended. The payload is never part of
//! it: it can hold secrets (JOB-003), and `target` says what the job acts on
//! without one.
//!
//! A cancel goes through [`queue::cancel_jobs`], so a waiting task ends
//! `cancelled` at once, and one a worker is running is asked to stop and ends
//! `cancelled` when its handler gives up (JOB-006).

use oxploy_infra::db::entities::enums::{JobActor, JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::Serialize;
use time::OffsetDateTime;
use tracing::instrument;

use crate::queue::{self, Cancelled, QueueError};

/// Who started a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskActor {
    /// What kind of principal it is.
    #[serde(rename = "type")]
    pub kind: Option<JobActor>,
    /// The user, application, Git provider or schedule. `None` for the
    /// server itself, and for a task queued before the actor was recorded.
    pub id: Option<String>,
}

/// One task of the history. It never carries the job's payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Task {
    /// The job's id.
    pub id: String,
    /// What kind of long work it is.
    pub kind: JobKind,
    /// Where it is in its life: `queued`, `running`, `cancel_requested`,
    /// `done`, `failed`, `cancelled` or `interrupted`.
    pub status: JobStatus,
    /// What it acts on, in a form that holds no secret.
    pub target: Option<String>,
    /// The server the work runs on, when it belongs to one.
    pub server_id: Option<String>,
    /// Who started it.
    pub actor: TaskActor,
    /// The `deployment` row that follows the job, when it has one.
    pub deployment_id: Option<String>,
    /// How many times a worker has claimed it.
    pub attempt: i32,
    /// When it was put on the queue.
    #[serde(with = "time::serde::rfc3339")]
    pub queued_at: OffsetDateTime,
    /// When a worker last claimed it.
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    /// When it ended.
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// How long workers have run it: what is recorded, and for a task a
    /// worker holds now, the time since that worker claimed it.
    pub duration_ms: i64,
    /// Why it failed.
    pub error: Option<String>,
    /// What its handler produced, when it ended `done`.
    pub result: Option<serde_json::Value>,
}

impl Task {
    /// The task as the job row holds it.
    #[must_use]
    pub fn of(job: &job::Model) -> Self {
        let now_running = matches!(job.status, JobStatus::Running | JobStatus::CancelRequested)
            .then_some(job.started_at)
            .flatten()
            .map_or(0, |started| {
                let ran = (OffsetDateTime::now_utc() - started).whole_milliseconds().max(0);
                i64::try_from(ran).unwrap_or(i64::MAX)
            });
        Self {
            id: job.id.clone(),
            kind: job.kind,
            status: job.status,
            target: job.target.clone(),
            server_id: job.server_id.clone(),
            actor: TaskActor { kind: job.actor_type, id: job.actor_id.clone() },
            deployment_id: job
                .payload
                .get("deployment_id")
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            attempt: job.attempt,
            queued_at: job.created_at,
            started_at: job.started_at,
            finished_at: job.finished_at,
            duration_ms: job.duration_ms.saturating_add(now_running),
            error: job.error.clone(),
            result: job.result.clone(),
        }
    }
}

/// Which tasks a listing is about. A field that is set must match; a field
/// left empty matches every task.
#[derive(Debug, Clone, Copy, Default)]
pub struct TaskFilter<'a> {
    /// The server the work runs on (`server_id`).
    pub server_id: Option<&'a str>,
    /// Only tasks whose target contains this text.
    pub target: Option<&'a str>,
    /// Only tasks started by this user, application, provider or schedule.
    pub actor_id: Option<&'a str>,
    /// Only tasks of these kinds; empty matches every kind.
    pub kinds: &'a [JobKind],
    /// Only tasks in one of these states; empty matches every state.
    pub statuses: &'a [JobStatus],
}

/// One page of the history.
#[derive(Debug, Serialize)]
pub struct TaskPage {
    /// The tasks of this page, newest first.
    pub data: Vec<Task>,
    /// How many tasks match, on every page.
    pub total: u64,
}

fn filtered(filter: &TaskFilter<'_>) -> sea_orm::Select<job::Entity> {
    let mut query = job::Entity::find();
    if let Some(server_id) = filter.server_id {
        query = query.filter(job::Column::ServerId.eq(server_id));
    }
    if let Some(target) = filter.target {
        query = query.filter(job::Column::Target.contains(target));
    }
    if let Some(actor_id) = filter.actor_id {
        query = query.filter(job::Column::ActorId.eq(actor_id));
    }
    if !filter.kinds.is_empty() {
        query = query.filter(job::Column::Kind.is_in(filter.kinds.iter().copied()));
    }
    if !filter.statuses.is_empty() {
        query = query.filter(job::Column::Status.is_in(filter.statuses.iter().copied()));
    }
    query.order_by_desc(job::Column::CreatedAt).order_by_desc(job::Column::Id)
}

/// A page of the task history, newest first.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read fails.
#[instrument(skip_all, fields(server_id = ?filter.server_id, target = ?filter.target))]
pub async fn list(
    db: &DatabaseConnection,
    filter: TaskFilter<'_>,
    page: u64,
    per_page: u64,
) -> Result<TaskPage, QueueError> {
    let total = filtered(&filter).count(db).await?;
    let tasks =
        filtered(&filter).offset(page.saturating_sub(1) * per_page).limit(per_page).all(db).await?;
    Ok(TaskPage { data: tasks.iter().map(Task::of).collect(), total })
}

/// One task of the history.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if the read fails.
#[instrument(skip_all, fields(job_id))]
pub async fn find(db: &DatabaseConnection, job_id: &str) -> Result<Option<Task>, QueueError> {
    Ok(queue::find_job(db, job_id).await?.as_ref().map(Task::of))
}

/// What became of a task that was asked to cancel.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CancelOutcome {
    /// It was waiting, and it ended `cancelled`: it will never run.
    Cancelled {
        /// The task as it is now.
        task: Task,
    },
    /// A worker is running it; it was asked to stop, and it ends `cancelled`
    /// when its handler gives up, or `done` or `failed` if it finishes first.
    Stopping {
        /// The task as it is now.
        task: Task,
    },
    /// It had already left the queue, so there was nothing to cancel.
    Finished {
        /// The task as it is now.
        task: Task,
    },
}

/// Ask to cancel the task `job_id`, through the queue.
///
/// Returns `None` when no job has that id.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a move fails.
#[instrument(skip_all, fields(job_id))]
pub async fn cancel(
    db: &DatabaseConnection,
    job_id: &str,
) -> Result<Option<CancelOutcome>, QueueError> {
    let Some(job) = queue::find_job(db, job_id).await? else {
        return Ok(None);
    };
    let Cancelled { cancelled, stopping } = queue::cancel_jobs(db, vec![job]).await?;
    // The dump an import staged goes with it: nothing reads it once the job is cancelled.
    for row in &cancelled {
        crate::db_import::discard_staged(row).await;
    }
    let moved = cancelled.into_iter().chain(stopping).next();
    Ok(Some(match moved {
        Some(row) if row.status == JobStatus::Cancelled => {
            CancelOutcome::Cancelled { task: Task::of(&row) }
        }
        Some(row) => CancelOutcome::Stopping { task: Task::of(&row) },
        None => CancelOutcome::Finished {
            task: Task::of(
                &queue::find_job(db, job_id)
                    .await?
                    .ok_or_else(|| QueueError::NotFound(job_id.to_owned()))?,
            ),
        },
    }))
}

#[cfg(test)]
mod tests {
    use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
    use serde_json::json;
    use time::{Duration, OffsetDateTime};

    use super::{Task, TaskActor};

    #[test]
    fn a_task_writes_its_times_as_iso_text() -> serde_json::Result<()> {
        let queued_at = OffsetDateTime::UNIX_EPOCH;
        let task = Task {
            id: "job-1".to_owned(),
            kind: JobKind::Deploy,
            status: JobStatus::Running,
            target: None,
            server_id: None,
            actor: TaskActor { kind: None, id: None },
            deployment_id: None,
            attempt: 1,
            queued_at,
            started_at: Some(queued_at + Duration::seconds(5)),
            finished_at: None,
            duration_ms: 0,
            error: None,
            result: None,
        };

        let written = serde_json::to_value(&task)?;

        assert_eq!(written["queued_at"], json!("1970-01-01T00:00:00Z"));
        assert_eq!(written["started_at"], json!("1970-01-01T00:00:05Z"));
        assert_eq!(written["finished_at"], json!(null));
        Ok(())
    }
}
