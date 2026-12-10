//! The `traffic_rollup` table: what was counted of the access log of a
//! proxy, per resource (OBS-019).
//!
//! One row is one value of one dimension of one bucket of one resource on
//! one server; see the migration that creates the table and
//! `oxploy_monitoring::traffic`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row of traffic analytics.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "traffic_rollup")]
pub struct Model {
    /// The server, as `server_traffic` keys it: `local` for the host the
    /// panel runs on.
    #[sea_orm(primary_key, auto_increment = false, column_name = "server_id")]
    pub server_id: String,
    /// `application` or `compose`.
    #[sea_orm(primary_key, auto_increment = false, column_name = "resource_type")]
    pub resource_type: String,
    /// The id of the resource.
    #[sea_orm(primary_key, auto_increment = false, column_name = "resource_id")]
    pub resource_id: String,
    /// `hourly` or `daily`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub grain: String,
    /// The start of the hour or day, UTC.
    #[sea_orm(primary_key, auto_increment = false)]
    pub bucket: TimeDateTimeWithTimeZone,
    /// `total`, `host`, `path`, `country` or `visitor`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub dimension: String,
    /// The host, path, country or visitor key; empty for the total.
    #[sea_orm(primary_key, auto_increment = false)]
    pub value: String,
    /// Requests.
    pub requests: i64,
    /// Bytes of the requests.
    #[sea_orm(column_name = "bytes_in")]
    pub bytes_in: i64,
    /// Bytes of the answers.
    #[sea_orm(column_name = "bytes_out")]
    pub bytes_out: i64,
    /// Requests answered `2xx`.
    #[sea_orm(column_name = "s2xx")]
    pub s2xx: i64,
    /// Requests answered `3xx`.
    #[sea_orm(column_name = "s3xx")]
    pub s3xx: i64,
    /// Requests answered `4xx`.
    #[sea_orm(column_name = "s4xx")]
    pub s4xx: i64,
    /// Requests answered `5xx`.
    #[sea_orm(column_name = "s5xx")]
    pub s5xx: i64,
    /// Milliseconds the requests took, added up.
    #[sea_orm(column_name = "duration_ms_sum")]
    pub duration_ms_sum: i64,
    /// Whether an hourly row was added up into the daily rows of its day.
    pub folded: bool,
    /// When the row was last written.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// This table is reached by the resource it names.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
