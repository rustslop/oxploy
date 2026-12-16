//! The `analytics_event` table: one web-analytics pageview, custom event or performance entry (APM-001/003).
//!
//! See the migration that creates the table (`m20261216_000001`) and
//! `oxploy_api::routers::observability` / `oxploy_jobs::observability`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One row.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "analytics_event")]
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
    /// `visitor_hash`.
    #[sea_orm(column_name = "visitor_hash")]
    pub visitor_hash: String,
    /// `session_hash`.
    #[sea_orm(column_name = "session_hash")]
    pub session_hash: Option<String>,
    /// `ip_hash`.
    #[sea_orm(column_name = "ip_hash")]
    pub ip_hash: Option<String>,
    /// `page_path`.
    #[sea_orm(column_name = "page_path")]
    pub page_path: Option<String>,
    /// `page_url`.
    #[sea_orm(column_name = "page_url")]
    pub page_url: Option<String>,
    /// `referrer_host`.
    #[sea_orm(column_name = "referrer_host")]
    pub referrer_host: Option<String>,
    /// `source`.
    #[sea_orm(column_name = "source")]
    pub source: String,
    /// `medium`.
    #[sea_orm(column_name = "medium")]
    pub medium: Option<String>,
    /// `campaign`.
    #[sea_orm(column_name = "campaign")]
    pub campaign: Option<String>,
    /// `event_name`.
    #[sea_orm(column_name = "event_name")]
    pub event_name: Option<String>,
    /// `browser`.
    #[sea_orm(column_name = "browser")]
    pub browser: String,
    /// `os`.
    #[sea_orm(column_name = "os")]
    pub os: String,
    /// `device`.
    #[sea_orm(column_name = "device")]
    pub device: String,
    /// `is_bot`.
    #[sea_orm(column_name = "is_bot")]
    pub is_bot: bool,
    /// `metrics`.
    #[sea_orm(column_name = "metrics")]
    pub metrics: Json,
    /// `properties`.
    #[sea_orm(column_name = "properties")]
    pub properties: Json,
    /// `created_at`.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
}

/// Reached through its project settings; it has no other relation.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
