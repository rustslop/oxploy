//! The `obs_settings` table: whether application observability is on for a project, its ingest key hash, budgets and retention.
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "obs_settings")]
pub struct Model {
    /// `id` (primary key).
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    /// `project_id`.
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    /// `organization_id`.
    #[sea_orm(column_name = "organization_id")]
    pub organization_id: String,
    /// `enabled`.
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    /// `otel_enabled`.
    #[sea_orm(column_name = "otel_enabled")]
    pub otel_enabled: bool,
    /// `analytics_enabled`.
    #[sea_orm(column_name = "analytics_enabled")]
    pub analytics_enabled: bool,
    /// `error_tracking_enabled`.
    #[sea_orm(column_name = "error_tracking_enabled")]
    pub error_tracking_enabled: bool,
    /// `replay_enabled`.
    #[sea_orm(column_name = "replay_enabled")]
    pub replay_enabled: bool,
    /// `revenue_enabled`.
    #[sea_orm(column_name = "revenue_enabled")]
    pub revenue_enabled: bool,
    /// `log_search_enabled`.
    #[sea_orm(column_name = "log_search_enabled")]
    pub log_search_enabled: bool,
    /// `ingest_key_hash`.
    #[sea_orm(column_name = "ingest_key_hash")]
    pub ingest_key_hash: String,
    /// `revenue_secret_hash`.
    #[sea_orm(column_name = "revenue_secret_hash")]
    pub revenue_secret_hash: Option<String>,
    /// `revenue_provider`.
    #[sea_orm(column_name = "revenue_provider")]
    pub revenue_provider: String,
    /// `monthly_budget_bytes`.
    #[sea_orm(column_name = "monthly_budget_bytes")]
    pub monthly_budget_bytes: i64,
    /// `ingest_bytes_month`.
    #[sea_orm(column_name = "ingest_bytes_month")]
    pub ingest_bytes_month: i64,
    /// `dropped_events`.
    #[sea_orm(column_name = "dropped_events")]
    pub dropped_events: i64,
    /// `retention_days`.
    #[sea_orm(column_name = "retention_days")]
    pub retention_days: i32,
    /// `replay_retention_days`.
    #[sea_orm(column_name = "replay_retention_days")]
    pub replay_retention_days: i32,
    /// `mask_replay`.
    #[sea_orm(column_name = "mask_replay")]
    pub mask_replay: bool,
    /// `hash_ips`.
    #[sea_orm(column_name = "hash_ips")]
    pub hash_ips: bool,
    /// `filter_bots`.
    #[sea_orm(column_name = "filter_bots")]
    pub filter_bots: bool,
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
