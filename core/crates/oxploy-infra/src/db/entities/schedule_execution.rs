//! The `schedule_execution` table: one row per run of a schedule (OBS-022).
//!
//! One row is a run of the command of a schedule; see the migration that
//! creates the table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::ScheduleExecutionStatus;

/// A run of the command of a schedule, as its cron fired for it.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "schedule_execution")]
pub struct Model {
    /// ULID, generated when the run starts.
    #[sea_orm(primary_key, auto_increment = false, column_name = "scheduleExecutionId")]
    pub schedule_execution_id: String,
    /// The schedule that ran.
    #[sea_orm(column_name = "scheduleId")]
    pub schedule_id: String,
    /// The deployment whose log the run writes, where it made one.
    #[sea_orm(column_name = "deploymentId")]
    pub deployment_id: Option<String>,
    /// Whether the run is running, ended without an error or failed.
    pub status: ScheduleExecutionStatus,
    /// What the command wrote, its first bytes up to a limit.
    pub output: Option<String>,
    /// Why the run failed, or did nothing.
    pub error: Option<String>,
    /// How the command ended.
    #[sea_orm(column_name = "exitCode")]
    pub exit_code: Option<i32>,
    /// When the run started.
    #[sea_orm(column_name = "startedAt")]
    pub started_at: TimeDateTimeWithTimeZone,
    /// When the run ended.
    #[sea_orm(column_name = "finishedAt")]
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
}

/// This table is reached through [`super::schedule`], whose rows it follows.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
