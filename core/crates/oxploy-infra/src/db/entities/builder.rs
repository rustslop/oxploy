//! Maps to: no upstream table (P05.S14, BLD-022)
//!
//! One row is a builder: the machine a build runs on. A server Oxploy
//! reaches over SSH, or a cloud provider that starts an instance for one
//! run. See the migration that creates the table.

#![allow(missing_docs)]

use super::enums::BuilderTypeEnum;
use sea_orm::entity::prelude::*;

/// A builder: where the runs of the builds that name it are built.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "builder")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "builderId")]
    pub builder_id: String,
    #[sea_orm(unique)]
    pub name: String,
    pub description: Option<String>,
    /// Whether the builder is a server or a cloud provider's instance.
    #[sea_orm(column_name = "builderType")]
    pub builder_type: BuilderTypeEnum,
    /// What kind it is: a `ServerBuilder` or an `AwsBuilder`.
    pub config: Json,
    /// The keys the provider is asked with, encrypted; an AWS builder only.
    pub credentials: Option<String>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

// The table has no foreign key, so no relation; `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
