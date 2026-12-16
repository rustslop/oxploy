//! The `session_replay` table: one masked session-replay segment set (APM-004).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "session_replay")]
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
    /// `session_key`.
    #[sea_orm(column_name = "session_key")]
    pub session_key: String,
    /// `visitor_hash`.
    #[sea_orm(column_name = "visitor_hash")]
    pub visitor_hash: Option<String>,
    /// `events`.
    #[sea_orm(column_name = "events")]
    pub events: Json,
    /// `event_count`.
    #[sea_orm(column_name = "event_count")]
    pub event_count: i32,
    /// `size_bytes`.
    #[sea_orm(column_name = "size_bytes")]
    pub size_bytes: i64,
    /// `started_at`.
    #[sea_orm(column_name = "started_at")]
    pub started_at: Option<TimeDateTimeWithTimeZone>,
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
