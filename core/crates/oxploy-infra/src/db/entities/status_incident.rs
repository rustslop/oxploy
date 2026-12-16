//! The `status_incident` table: one incident on a status page (APM-013).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "status_incident")]
pub struct Model {
    /// `id` (primary key).
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    /// `page_id`.
    #[sea_orm(column_name = "page_id")]
    pub page_id: String,
    /// `settings_id`.
    #[sea_orm(column_name = "settings_id")]
    pub settings_id: String,
    /// `project_id`.
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    /// `title`.
    #[sea_orm(column_name = "title")]
    pub title: String,
    /// `body`.
    #[sea_orm(column_name = "body")]
    pub body: String,
    /// `status`.
    #[sea_orm(column_name = "status")]
    pub status: String,
    /// `updates`.
    #[sea_orm(column_name = "updates")]
    pub updates: Json,
    /// `created_at`.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// `updated_at`.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
    /// `resolved_at`.
    #[sea_orm(column_name = "resolved_at")]
    pub resolved_at: Option<TimeDateTimeWithTimeZone>,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
