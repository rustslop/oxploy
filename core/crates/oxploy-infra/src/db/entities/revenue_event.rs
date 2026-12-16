//! The `revenue_event` table: one verified payment-provider event, counted once (APM-017).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "revenue_event")]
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
    /// `provider`.
    #[sea_orm(column_name = "provider")]
    pub provider: String,
    /// `provider_event_id`.
    #[sea_orm(column_name = "provider_event_id")]
    pub provider_event_id: String,
    /// `kind`.
    #[sea_orm(column_name = "kind")]
    pub kind: String,
    /// `amount_cents`.
    #[sea_orm(column_name = "amount_cents")]
    pub amount_cents: i64,
    /// `currency`.
    #[sea_orm(column_name = "currency")]
    pub currency: String,
    /// `customer_ref`.
    #[sea_orm(column_name = "customer_ref")]
    pub customer_ref: Option<String>,
    /// `occurred_at`.
    #[sea_orm(column_name = "occurred_at")]
    pub occurred_at: TimeDateTimeWithTimeZone,
    /// `received_at`.
    #[sea_orm(column_name = "received_at")]
    pub received_at: TimeDateTimeWithTimeZone,
    /// `payload`.
    #[sea_orm(column_name = "payload")]
    pub payload: Json,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
