//! `ai_skill` table (P26, AIX-007).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_skill")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `name`.
    pub name: String,
    /// `content`.
    pub content: String,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
    /// `updated_at`.
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
