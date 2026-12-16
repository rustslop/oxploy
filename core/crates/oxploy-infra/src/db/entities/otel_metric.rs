//! The `otel_metric` table: one OpenTelemetry metric point stored from OTLP ingest (APM-008).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "otel_metric")]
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
    /// `unit`.
    #[sea_orm(column_name = "unit")]
    pub unit: String,
    /// `kind`.
    #[sea_orm(column_name = "kind")]
    pub kind: String,
    /// `service_name`.
    #[sea_orm(column_name = "service_name")]
    pub service_name: Option<String>,
    /// `timestamp_unix_nano`.
    #[sea_orm(column_name = "timestamp_unix_nano")]
    pub timestamp_unix_nano: i64,
    /// `value`.
    #[sea_orm(column_name = "value")]
    pub value: f64,
    /// `count`.
    #[sea_orm(column_name = "count")]
    pub count: Option<i64>,
    /// `attributes`.
    #[sea_orm(column_name = "attributes")]
    pub attributes: Json,
    /// `ingested_at`.
    #[sea_orm(column_name = "ingested_at")]
    pub ingested_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
