//! The `error_group` table: errors grouped by fingerprint (APM-007).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "error_group")]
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
    /// `fingerprint`.
    #[sea_orm(column_name = "fingerprint")]
    pub fingerprint: String,
    /// `title`.
    #[sea_orm(column_name = "title")]
    pub title: String,
    /// `culprit`.
    #[sea_orm(column_name = "culprit")]
    pub culprit: String,
    /// `level`.
    #[sea_orm(column_name = "level")]
    pub level: String,
    /// `exception_type`.
    #[sea_orm(column_name = "exception_type")]
    pub exception_type: String,
    /// `count`.
    #[sea_orm(column_name = "count")]
    pub count: i64,
    /// `first_seen`.
    #[sea_orm(column_name = "first_seen")]
    pub first_seen: TimeDateTimeWithTimeZone,
    /// `last_seen`.
    #[sea_orm(column_name = "last_seen")]
    pub last_seen: TimeDateTimeWithTimeZone,
    /// `status`.
    #[sea_orm(column_name = "status")]
    pub status: String,
    /// `sample_event_id`.
    #[sea_orm(column_name = "sample_event_id")]
    pub sample_event_id: Option<String>,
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
