//! `ai_pending_action` table (P26, AIX-002).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_pending_action")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `requested_by`.
    pub requested_by: String,
    /// `kind`.
    pub kind: String,
    /// `payload_json`.
    pub payload_json: Json,
    /// `status`.
    pub status: String,
    /// `result_json`.
    pub result_json: Option<Json>,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
    /// `decided_at`.
    pub decided_at: Option<TimeDateTimeWithTimeZone>,
    /// `decided_by`.
    pub decided_by: Option<String>,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
