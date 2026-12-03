//! Maps to: no upstream table (P05.S12, APP-022)
//!
//! One row is a dependency edge; see the migration that creates the table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A service dependency edge within a project.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "service_dependency")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub dependency_id: String,
    pub project_id: String,
    pub service_type: String,
    pub service_id: String,
    pub depends_on_type: String,
    pub depends_on_id: String,
    pub created_at: DateTimeWithTimeZone,
}

// The table has no foreign key, so no relation; `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
