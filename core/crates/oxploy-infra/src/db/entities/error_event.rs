//! The `error_event` table: one Sentry-compatible error event (APM-006).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "error_event")]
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
    /// `group_id`.
    #[sea_orm(column_name = "group_id")]
    pub group_id: Option<String>,
    /// `sentry_event_id`.
    #[sea_orm(column_name = "sentry_event_id")]
    pub sentry_event_id: String,
    /// `level`.
    #[sea_orm(column_name = "level")]
    pub level: String,
    /// `platform`.
    #[sea_orm(column_name = "platform")]
    pub platform: String,
    /// `title`.
    #[sea_orm(column_name = "title")]
    pub title: String,
    /// `culprit`.
    #[sea_orm(column_name = "culprit")]
    pub culprit: String,
    /// `exception_type`.
    #[sea_orm(column_name = "exception_type")]
    pub exception_type: Option<String>,
    /// `exception_value`.
    #[sea_orm(column_name = "exception_value")]
    pub exception_value: Option<String>,
    /// `message`.
    #[sea_orm(column_name = "message")]
    pub message: Option<String>,
    /// `stacktrace`.
    #[sea_orm(column_name = "stacktrace")]
    pub stacktrace: Json,
    /// `tags`.
    #[sea_orm(column_name = "tags")]
    pub tags: Json,
    /// `received_at`.
    #[sea_orm(column_name = "received_at")]
    pub received_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
