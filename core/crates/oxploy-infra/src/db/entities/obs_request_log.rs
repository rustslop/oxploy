//! The `obs_request_log` table: one proxy request line kept for request analytics (APM-016).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "obs_request_log")]
pub struct Model {
    /// `id` (primary key).
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    /// `settings_id`.
    #[sea_orm(column_name = "settings_id")]
    pub settings_id: String,
    /// `project_id`.
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    /// `server_id`.
    #[sea_orm(column_name = "server_id")]
    pub server_id: Option<String>,
    /// `service_name`.
    #[sea_orm(column_name = "service_name")]
    pub service_name: Option<String>,
    /// `method`.
    #[sea_orm(column_name = "method")]
    pub method: String,
    /// `route`.
    #[sea_orm(column_name = "route")]
    pub route: String,
    /// `path`.
    #[sea_orm(column_name = "path")]
    pub path: String,
    /// `status_code`.
    #[sea_orm(column_name = "status_code")]
    pub status_code: i32,
    /// `latency_ms`.
    #[sea_orm(column_name = "latency_ms")]
    pub latency_ms: i32,
    /// `ip_hash`.
    #[sea_orm(column_name = "ip_hash")]
    pub ip_hash: Option<String>,
    /// `request_at`.
    #[sea_orm(column_name = "request_at")]
    pub request_at: Option<TimeDateTimeWithTimeZone>,
    /// `created_at`.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
