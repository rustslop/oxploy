//! The `alarm` table: one alarm: firing, resolved or silenced (APM-015).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "alarm")]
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
    /// `kind`.
    #[sea_orm(column_name = "kind")]
    pub kind: String,
    /// `source_id`.
    #[sea_orm(column_name = "source_id")]
    pub source_id: String,
    /// `name`.
    #[sea_orm(column_name = "name")]
    pub name: String,
    /// `severity`.
    #[sea_orm(column_name = "severity")]
    pub severity: String,
    /// `status`.
    #[sea_orm(column_name = "status")]
    pub status: String,
    /// `message`.
    #[sea_orm(column_name = "message")]
    pub message: String,
    /// `fired_at`.
    #[sea_orm(column_name = "fired_at")]
    pub fired_at: TimeDateTimeWithTimeZone,
    /// `resolved_at`.
    #[sea_orm(column_name = "resolved_at")]
    pub resolved_at: Option<TimeDateTimeWithTimeZone>,
    /// `silenced_until`.
    #[sea_orm(column_name = "silenced_until")]
    pub silenced_until: Option<TimeDateTimeWithTimeZone>,
    /// `last_notified_at`.
    #[sea_orm(column_name = "last_notified_at")]
    pub last_notified_at: Option<TimeDateTimeWithTimeZone>,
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
