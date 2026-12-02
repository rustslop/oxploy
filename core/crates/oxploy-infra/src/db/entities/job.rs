//! The `job` table: the queue of decision D-06. One row per unit of long work.

use std::fmt;

use sea_orm::entity::prelude::*;

use super::enums::{JobActor, JobKind, JobStatus};

/// One queued, running or finished unit of long work.
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "job")]
pub struct Model {
    /// ULID, generated when the job is put on the queue.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Which payload the row carries, and so which worker runs it.
    pub kind: JobKind,
    /// What the worker needs to do the work. It can hold secrets, so `Debug`
    /// does not print it.
    pub payload: Json,
    /// The server the work runs on, when it belongs to one.
    pub server_id: Option<String>,
    /// Where the job is in its life. Only the queue's transition function writes it.
    pub status: JobStatus,
    /// How many times a worker has claimed the job.
    pub attempt: i32,
    /// The earliest time a worker may claim the job.
    pub run_after: TimeDateTimeWithTimeZone,
    /// The worker that claimed the job, while it holds the job and after it finished it.
    pub locked_by: Option<String>,
    /// When the worker last said it was alive, or had to let go of the job.
    pub heartbeat_at: Option<TimeDateTimeWithTimeZone>,
    /// When the job was put on the queue.
    pub created_at: TimeDateTimeWithTimeZone,
    /// When a worker last claimed the job.
    pub started_at: Option<TimeDateTimeWithTimeZone>,
    /// When the job reached `done`, `failed` or `cancelled`.
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
    /// Why the job failed.
    pub error: Option<String>,
    /// What kind of principal started the job. `None` on a job that was queued
    /// before the column existed.
    pub actor_type: Option<JobActor>,
    /// Who started the job: a user, an application, a Git provider or a
    /// schedule, as `actor_type` says.
    pub actor_id: Option<String>,
    /// What the job acts on, in a form that holds no secret: an application, a
    /// compose, a backup, a database or a server.
    pub target: Option<String>,
    /// How long workers have run the job in total, over every claim.
    pub duration_ms: i64,
    /// What the handler produced when the job ended `done`. A failed job keeps
    /// its reason in `error`, and a cancelled job has none.
    pub result: Option<Json>,
}

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("job::Model")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("payload", &"<not printed: it can hold secrets>")
            .field("server_id", &self.server_id)
            .field("status", &self.status)
            .field("attempt", &self.attempt)
            .field("run_after", &self.run_after)
            .field("locked_by", &self.locked_by)
            .field("heartbeat_at", &self.heartbeat_at)
            .field("created_at", &self.created_at)
            .field("started_at", &self.started_at)
            .field("finished_at", &self.finished_at)
            .field("error", &self.error)
            .field("actor_type", &self.actor_type)
            .field("actor_id", &self.actor_id)
            .field("target", &self.target)
            .field("duration_ms", &self.duration_ms)
            .field("result", &self.result)
            .finish()
    }
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
