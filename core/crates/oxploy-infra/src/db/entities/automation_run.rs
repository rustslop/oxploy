//! One run of a procedure, action, repo, batch or sync (P20).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "automation_run")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `procedure`, `action`, `repo`, `batch` or `sync`.
    pub kind: String,
    pub procedure_id: Option<String>,
    pub action_id: Option<String>,
    pub repo_id: Option<String>,
    pub sync_id: Option<String>,
    /// The queue job that runs (or ran) this run.
    pub job_id: Option<String>,
    /// `queued`, `running`, `done`, `failed` or `cancelled`.
    pub status: String,
    /// Per-stage step outcomes as JSON, written as the run progresses.
    pub stage_results: Option<Json>,
    /// Captured output of the run (script stdout/stderr, cut at a limit).
    pub output: Option<String>,
    pub error: Option<String>,
    pub actor_user_id: Option<String>,
    pub started_at: Option<TimeDateTimeWithTimeZone>,
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
    pub created_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
