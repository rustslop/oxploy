//! `ai_agent_run` table (P26, AIX-003).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_agent_run")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub workflow_id: String,
    pub project_id: String,
    pub status: String,
    pub trigger_event_json: Json,
    pub transcript_json: Json,
    pub pr_url: Option<String>,
    pub error: Option<String>,
    pub spent_cents: i64,
    pub budget_cents: i64,
    pub started_at: TimeDateTimeWithTimeZone,
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
