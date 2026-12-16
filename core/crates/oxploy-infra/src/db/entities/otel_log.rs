//! The `otel_log` table: one log record from OTLP or an agent, searchable centrally (APM-011).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "otel_log")]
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
    /// `timestamp_unix_nano`.
    #[sea_orm(column_name = "timestamp_unix_nano")]
    pub timestamp_unix_nano: i64,
    /// `severity_number`.
    #[sea_orm(column_name = "severity_number")]
    pub severity_number: i32,
    /// `severity_text`.
    #[sea_orm(column_name = "severity_text")]
    pub severity_text: String,
    /// `body`.
    #[sea_orm(column_name = "body")]
    pub body: String,
    /// `service_name`.
    #[sea_orm(column_name = "service_name")]
    pub service_name: Option<String>,
    /// `trace_id`.
    #[sea_orm(column_name = "trace_id")]
    pub trace_id: Option<String>,
    /// `span_id`.
    #[sea_orm(column_name = "span_id")]
    pub span_id: Option<String>,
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
