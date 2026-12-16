//! The `uptime_check` table: one uptime check result (APM-012).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "uptime_check")]
pub struct Model {
    /// `id` (primary key).
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    /// `monitor_id`.
    #[sea_orm(column_name = "monitor_id")]
    pub monitor_id: String,
    /// `settings_id`.
    #[sea_orm(column_name = "settings_id")]
    pub settings_id: String,
    /// `project_id`.
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    /// `ok`.
    #[sea_orm(column_name = "ok")]
    pub ok: bool,
    /// `status_code`.
    #[sea_orm(column_name = "status_code")]
    pub status_code: Option<i32>,
    /// `latency_ms`.
    #[sea_orm(column_name = "latency_ms")]
    pub latency_ms: i32,
    /// `error`.
    #[sea_orm(column_name = "error")]
    pub error: Option<String>,
    /// `checked_at`.
    #[sea_orm(column_name = "checked_at")]
    pub checked_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
