//! `ai_gateway_provider` table (P26, AIX-001).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_gateway_provider")]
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
    /// `kind`.
    pub kind: String,
    /// `api_base_url`.
    pub api_base_url: String,
    /// `api_key_encrypted`.
    pub api_key_encrypted: String,
    /// `default_model`.
    pub default_model: String,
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
