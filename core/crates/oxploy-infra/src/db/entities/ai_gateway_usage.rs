//! `ai_gateway_usage` table (P26, AIX-001).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_gateway_usage")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `key_id`; none for a call of the panel itself.
    pub key_id: Option<String>,
    /// `provider_id`.
    pub provider_id: Option<String>,
    pub model: String,
    /// `endpoint`.
    pub endpoint: String,
    /// `prompt_tokens`.
    pub prompt_tokens: i64,
    /// `completion_tokens`.
    pub completion_tokens: i64,
    /// `total_tokens`.
    pub total_tokens: i64,
    /// `cost_cents`.
    pub cost_cents: i64,
    pub cost_micro_usd: i64,
    pub cache_creation_tokens: i64,
    pub cache_read_tokens: i64,
    pub price_source: String,
    /// `status_code`.
    pub status_code: i32,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
