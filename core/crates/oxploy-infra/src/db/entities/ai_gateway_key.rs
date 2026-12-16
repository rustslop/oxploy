//! `ai_gateway_key` table (P26, AIX-001).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_gateway_key")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub project_id: String,
    pub organization_id: String,
    pub name: String,
    pub key_hash: String,
    pub key_prefix: String,
    pub budget_cents: i64,
    pub spent_cents: i64,
    pub rate_limit_per_minute: i32,
    pub prompt_logging: bool,
    pub is_enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
