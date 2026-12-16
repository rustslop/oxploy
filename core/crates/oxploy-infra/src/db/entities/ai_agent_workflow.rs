//! `ai_agent_workflow` table (P26, AIX-003).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_agent_workflow")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub trigger_kind: String,
    pub trigger_config_json: Json,
    pub tool_allowlist_json: Json,
    pub budget_cents: i64,
    pub memory_json: Json,
    pub is_enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
