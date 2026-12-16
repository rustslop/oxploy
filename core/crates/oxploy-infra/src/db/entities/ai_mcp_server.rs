//! `ai_mcp_server` table (P26, AIX-008).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_mcp_server")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub url: String,
    pub allowlist_json: Json,
    pub is_enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
