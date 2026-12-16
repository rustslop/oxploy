//! `sandbox` table (P26, AIX-004/AIX-005).
#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sandbox")]
/// Row model.
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// `project_id`.
    pub project_id: String,
    /// `provider`.
    pub provider: String,
    /// `status`.
    pub status: String,
    /// `image`.
    pub image: String,
    /// `container_id`.
    pub container_id: Option<String>,
    /// `egress_allowlist_json`.
    pub egress_allowlist_json: Json,
    /// `cpu_limit_millicores`.
    pub cpu_limit_millicores: i32,
    /// `memory_mb`.
    pub memory_mb: i32,
    /// `timeout_seconds`.
    pub timeout_seconds: i32,
    /// `node_id`.
    pub node_id: Option<String>,
    /// `preview_enabled`.
    pub preview_enabled: bool,
    /// `created_at`.
    pub created_at: TimeDateTimeWithTimeZone,
    /// `expires_at`.
    pub expires_at: Option<TimeDateTimeWithTimeZone>,
}

/// No relations.
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
