//! `ai_gateway_key` table (P26, AIX-001).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_gateway_key")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `organization_id`.
    pub organization_id: String,
    /// `name`.
    pub name: String,
    /// `key_hash`.
    pub key_hash: String,
    /// `key_prefix`.
    pub key_prefix: String,
    /// `budget_cents`.
    pub budget_cents: i64,
    /// `spent_cents`.
    pub spent_cents: i64,
    pub spent_micro_usd: i64,
    /// `rate_limit_per_minute`.
    pub rate_limit_per_minute: i32,
    /// `prompt_logging`.
    pub prompt_logging: bool,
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
