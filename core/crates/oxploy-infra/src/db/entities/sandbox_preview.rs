//! `sandbox_preview` table (P26, AIX-006).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sandbox_preview")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `sandbox_id`.
    pub sandbox_id: String,
    /// `port`.
    pub port: i32,
    /// `token_hash`.
    pub token_hash: String,
    /// `enabled`.
    pub enabled: bool,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
