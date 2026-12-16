//! `sandbox` table (P26, AIX-004/AIX-005).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sandbox")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub project_id: String,
    pub provider: String,
    pub status: String,
    pub image: String,
    pub container_id: Option<String>,
    pub egress_allowlist_json: Json,
    pub cpu_limit_millicores: i32,
    pub memory_mb: i32,
    pub timeout_seconds: i32,
    pub node_id: Option<String>,
    pub preview_enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub expires_at: Option<TimeDateTimeWithTimeZone>,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
