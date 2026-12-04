//! Maps to: no upstream table (P05.S14, BLD-022)
//!
//! One row is a cloud instance a builder started for one run of a build.
//! The row is written before the provider is asked for the instance, so the
//! instance is known to the panel whatever happens next: after a failed
//! build, or after a restart of the panel in the middle of one, what is not
//! `terminated` is asked to terminate again.

#![allow(missing_docs)]

use super::enums::CloudInstanceStatus;
use sea_orm::entity::prelude::*;

/// A cloud instance a builder started for one run of a build.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cloud_builder_instance")]
pub struct Model {
    /// Oxploy's own id of the record, and the token the provider is asked with.
    #[sea_orm(primary_key, auto_increment = false, column_name = "leaseId")]
    pub lease_id: String,
    /// The job of the run that started the instance.
    #[sea_orm(column_name = "jobId")]
    pub job_id: String,
    /// Which run of that job, as the job counts its attempts from one.
    pub attempt: i32,
    /// The builder the instance was started for.
    #[sea_orm(column_name = "builderId")]
    pub builder_id: String,
    /// The builder's name, as it was when the instance was started.
    #[sea_orm(column_name = "builderName")]
    pub builder_name: String,
    /// The provider's region the instance is in.
    pub region: String,
    /// The provider's id of the instance; `None` until the provider has answered.
    #[sea_orm(column_name = "cloudInstanceId")]
    pub cloud_instance_id: Option<String>,
    /// The address the panel connected on.
    pub address: Option<String>,
    /// What became of the instance.
    pub status: CloudInstanceStatus,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// When the provider confirmed the termination.
    #[sea_orm(column_name = "terminatedAt")]
    pub terminated_at: Option<TimeDateTimeWithTimeZone>,
    /// Why the last attempt to terminate the instance failed.
    pub error: Option<String>,
}

// The table has no foreign key, so no relation; `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
