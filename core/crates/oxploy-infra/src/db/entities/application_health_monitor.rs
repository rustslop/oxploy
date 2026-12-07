//! The `application_health_monitor` table: the policy of the health monitor
//! of an application, and what it counted (OBS-023).
//!
//! One row is an application the monitor watches; see the migration that
//! creates the table and `oxploy_jobs::app_health`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The policy of the health monitor of an application, and its counters.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "application_health_monitor")]
pub struct Model {
    /// The application.
    #[sea_orm(primary_key, auto_increment = false, column_name = "application_id")]
    pub application_id: String,
    /// How many checks in a row must fail before the application is
    /// restarted.
    pub failure_threshold: i32,
    /// How many times the monitor restarts the application while it keeps
    /// failing before it stops and tells the channels; `0` never restarts.
    pub max_restarts: i32,
    /// Seconds between two checks.
    pub interval_secs: i32,
    /// Checks in a row that failed since the last restart decision.
    pub consecutive_failures: i32,
    /// Restarts made since the application last answered.
    pub restarts: i32,
    /// Whether `max_restarts` was reached and the channels were told.
    pub limit_reached: bool,
    /// `healthy`, `unhealthy` or `unknown`: the last check.
    pub last_status: Option<String>,
    /// When the application was last checked.
    pub last_checked_at: Option<TimeDateTimeWithTimeZone>,
    /// When the monitor last restarted the application.
    pub last_restarted_at: Option<TimeDateTimeWithTimeZone>,
    /// When the row was made.
    pub created_at: TimeDateTimeWithTimeZone,
    /// When the row was last written.
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// This table is reached through [`super::application`], whose rows it follows.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
