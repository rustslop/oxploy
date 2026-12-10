//! The `application_health_result` table: one row per check of the health
//! monitor of an application (OBS-023).
//!
//! One row is a check; see the migration that creates the table and
//! `oxploy_jobs::app_health`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The result of one check of an application.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "application_health_result")]
pub struct Model {
    /// ULID, made when the check is kept.
    #[sea_orm(primary_key, auto_increment = false, column_name = "health_result_id")]
    pub health_result_id: String,
    /// The application.
    #[sea_orm(column_name = "application_id")]
    pub application_id: String,
    /// The server the application was checked on: `None` for the host the
    /// panel runs on.
    #[sea_orm(column_name = "server_id")]
    pub server_id: Option<String>,
    /// `healthy`, `unhealthy` or `unknown`.
    pub status: String,
    /// How long the check took.
    #[sea_orm(column_name = "duration_ms")]
    pub duration_ms: i32,
    /// How the probe of the application ended, where it ran.
    #[sea_orm(column_name = "exit_code")]
    pub exit_code: Option<i32>,
    /// Why the application did not answer, or could not be asked.
    pub reason: Option<String>,
    /// Whether this check made the monitor restart the application.
    pub restarted: bool,
    /// Why the restart failed, where it did.
    #[sea_orm(column_name = "restart_error")]
    pub restart_error: Option<String>,
    /// When the application was checked.
    #[sea_orm(column_name = "checked_at")]
    pub checked_at: TimeDateTimeWithTimeZone,
}

/// This table is reached through [`super::application`], whose rows it follows.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
