//! `sandbox_preview` table (P26, AIX-006).
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sandbox_preview")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub sandbox_id: String,
    pub port: i32,
    pub token_hash: String,
    pub enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
