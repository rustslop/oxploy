//! The `uptime_monitor` table: one HTTP uptime monitor (APM-012).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "uptime_monitor")]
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
    /// `name`.
    #[sea_orm(column_name = "name")]
    pub name: String,
    /// `url`.
    #[sea_orm(column_name = "url")]
    pub url: String,
    /// `method`.
    #[sea_orm(column_name = "method")]
    pub method: String,
    /// `expected_status`.
    #[sea_orm(column_name = "expected_status")]
    pub expected_status: i32,
    /// `interval_secs`.
    #[sea_orm(column_name = "interval_secs")]
    pub interval_secs: i32,
    /// `timeout_secs`.
    #[sea_orm(column_name = "timeout_secs")]
    pub timeout_secs: i32,
    /// `enabled`.
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    /// `last_status`.
    #[sea_orm(column_name = "last_status")]
    pub last_status: Option<String>,
    /// `last_checked_at`.
    #[sea_orm(column_name = "last_checked_at")]
    pub last_checked_at: Option<TimeDateTimeWithTimeZone>,
    /// `last_status_code`.
    #[sea_orm(column_name = "last_status_code")]
    pub last_status_code: Option<i32>,
    /// `last_latency_ms`.
    #[sea_orm(column_name = "last_latency_ms")]
    pub last_latency_ms: Option<i32>,
    /// `consecutive_failures`.
    #[sea_orm(column_name = "consecutive_failures")]
    pub consecutive_failures: i32,
    /// Failed checks in a row that open an outage.
    #[sea_orm(column_name = "failure_threshold")]
    pub failure_threshold: i32,
    /// `created_at`.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// `updated_at`.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
