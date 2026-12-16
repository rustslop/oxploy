//! The `error_alert_rule` table: an alert rule over an error group (APM-007).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "error_alert_rule")]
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
    /// `group_id`.
    #[sea_orm(column_name = "group_id")]
    pub group_id: Option<String>,
    /// `threshold_count`.
    #[sea_orm(column_name = "threshold_count")]
    pub threshold_count: i64,
    /// `window_secs`.
    #[sea_orm(column_name = "window_secs")]
    pub window_secs: i64,
    /// `throttle_secs`.
    #[sea_orm(column_name = "throttle_secs")]
    pub throttle_secs: i64,
    /// `enabled`.
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    /// `last_fired_at`.
    #[sea_orm(column_name = "last_fired_at")]
    pub last_fired_at: Option<TimeDateTimeWithTimeZone>,
    /// `created_at`.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
