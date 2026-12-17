//! `ai_agent_workflow` table (P26, AIX-003).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_agent_workflow")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `name`.
    pub name: String,
    /// `trigger_kind`.
    pub trigger_kind: String,
    /// `trigger_config_json`.
    pub trigger_config_json: Json,
    /// `tool_allowlist_json`.
    pub tool_allowlist_json: Json,
    /// `budget_cents`.
    pub budget_cents: i64,
    /// `memory_json`.
    pub memory_json: Json,
    /// `is_enabled`.
    pub is_enabled: bool,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
    /// `updated_at`.
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
