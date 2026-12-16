//! `ai_agent_run` table (P26, AIX-003).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_agent_run")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `workflow_id`.
    pub workflow_id: String,
    /// `project_id`.
    pub project_id: String,
    /// `status`.
    pub status: String,
    /// `trigger_event_json`.
    pub trigger_event_json: Json,
    /// `transcript_json`.
    pub transcript_json: Json,
    /// `pr_url`.
    pub pr_url: Option<String>,
    /// `error`.
    pub error: Option<String>,
    /// `spent_cents`.
    pub spent_cents: i64,
    /// `budget_cents`.
    pub budget_cents: i64,
    /// `started_at`.
    pub started_at: TimeDateTimeWithTimeZone,
    /// `finished_at`.
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
