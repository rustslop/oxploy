//! The `otel_span` table: one OpenTelemetry span stored from OTLP ingest (APM-008).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "otel_span")]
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
    /// `trace_id`.
    #[sea_orm(column_name = "trace_id")]
    pub trace_id: String,
    /// `span_id`.
    #[sea_orm(column_name = "span_id")]
    pub span_id: String,
    /// `parent_span_id`.
    #[sea_orm(column_name = "parent_span_id")]
    pub parent_span_id: Option<String>,
    /// `name`.
    #[sea_orm(column_name = "name")]
    pub name: String,
    /// `kind`.
    #[sea_orm(column_name = "kind")]
    pub kind: i32,
    /// `service_name`.
    #[sea_orm(column_name = "service_name")]
    pub service_name: Option<String>,
    /// `start_unix_nano`.
    #[sea_orm(column_name = "start_unix_nano")]
    pub start_unix_nano: i64,
    /// `end_unix_nano`.
    #[sea_orm(column_name = "end_unix_nano")]
    pub end_unix_nano: i64,
    /// `duration_ns`.
    #[sea_orm(column_name = "duration_ns")]
    pub duration_ns: i64,
    /// `status_code`.
    #[sea_orm(column_name = "status_code")]
    pub status_code: i32,
    /// `is_genai`.
    #[sea_orm(column_name = "is_genai")]
    pub is_genai: bool,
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
