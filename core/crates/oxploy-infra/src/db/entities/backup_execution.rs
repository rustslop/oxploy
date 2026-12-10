//! The `backup_execution` table: one row per run of a backup (P08.S01).
//!
//! One row is a run of a `backup` job; see the migration that creates the
//! table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::JobStatus;

/// A run of a backup: what the `backup` job `job_id` did.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "backup_execution")]
pub struct Model {
    /// The `job` row that ran the backup. One job is one run.
    #[sea_orm(primary_key, auto_increment = false)]
    pub job_id: String,
    /// The backup that ran.
    pub backup_id: String,
    /// The deployment whose log the run writes, when it has one.
    pub deployment_id: Option<String>,
    /// Where the run is, as its job is.
    pub status: JobStatus,
    /// How many bytes the run uploaded, once its upload ended.
    pub size_bytes: Option<i64>,
    /// How long workers ran the job in total, over every claim.
    pub duration_ms: i64,
    /// The key of the file the run uploaded in its destination.
    pub file_key: Option<String>,
    /// Why the run failed, or why it was cancelled.
    pub error: Option<String>,
    /// When the run was put on the queue.
    pub created_at: TimeDateTimeWithTimeZone,
    /// When a worker last claimed the job.
    pub started_at: Option<TimeDateTimeWithTimeZone>,
    /// When the job reached `done`, `failed` or `cancelled`.
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
    /// The replica destination targeted by this run, when one was configured (BAK-013).
    pub replica_destination_id: Option<String>,
    /// Whether the replica copy succeeded (`Some(true)`), failed (`Some(false)`), or none was configured (`None`).
    pub replica_uploaded: Option<bool>,
    /// Warning detail when the replica upload failed; the backup itself still succeeded.
    pub replica_warning: Option<String>,
}

/// This table is reached through [`super::backup`], whose rows it follows.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
