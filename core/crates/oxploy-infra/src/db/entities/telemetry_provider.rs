//! The `telemetry_provider` table: where an organization sends what its
//! servers measure (OBS-018).
//!
//! One row is a backend and its settings; see the migration that creates the
//! table. `kind` and `settings` are read together into
//! [`oxploy_infra::server::telemetry::Settings`], and `signals` into
//! [`oxploy_infra::server::telemetry::Signal`].

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A backend an organization sends telemetry to.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "telemetry_provider")]
pub struct Model {
    /// ULID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "telemetryProviderId")]
    pub telemetry_provider_id: String,
    /// The organization the provider belongs to.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Name the organization gives it.
    pub name: String,
    /// Which backend: `otlp`, `loki`, `prometheus_remote_write`, `new_relic`,
    /// `influxdb`, `datadog`, `aws_cloudwatch`, `splunk_hec`,
    /// `elasticsearch` or `betterstack`.
    pub kind: String,
    /// Which signals go to it, as a JSON array: `logs`, `metrics`.
    pub signals: Json,
    /// The settings of the backend as one JSON object
    /// (`oxploy_infra::server::telemetry::Settings`), with its keys
    /// `enc:`-encrypted.
    pub settings: Json,
    /// Whether it ships: a disabled one is kept, and sends nothing.
    pub enabled: bool,
    /// When the row was made.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: TimeDateTimeWithTimeZone,
}

/// Reached through its organization; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
