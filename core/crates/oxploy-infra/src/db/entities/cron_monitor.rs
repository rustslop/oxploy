//! The `cron_monitor` table: one cron job expected to check in (APM-014).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cron_monitor")]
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
    /// `slug`.
    #[sea_orm(column_name = "slug")]
    pub slug: String,
    /// `expected_interval_secs`.
    #[sea_orm(column_name = "expected_interval_secs")]
    pub expected_interval_secs: i64,
    /// `grace_secs`.
    #[sea_orm(column_name = "grace_secs")]
    pub grace_secs: i64,
    /// `enabled`.
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    /// `last_checkin_at`.
    #[sea_orm(column_name = "last_checkin_at")]
    pub last_checkin_at: Option<TimeDateTimeWithTimeZone>,
    /// `last_status`.
    #[sea_orm(column_name = "last_status")]
    pub last_status: String,
    /// The severity of the alarm a missed check-in opens: `info`, `warning` or `error`.
    #[sea_orm(column_name = "severity")]
    pub severity: String,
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
