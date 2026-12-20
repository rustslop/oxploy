//! The plugin table (P22).

use sea_orm::entity::prelude::*;

/// One row of plugin.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "plugin")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The name.
    pub name: String,
    /// The version.
    pub version: String,
    /// The command.
    pub command: String,
    /// The working dir.
    pub working_dir: Option<String>,
    /// The port.
    pub port: Option<i32>,
    /// The permissions.
    pub permissions: String,
    /// The routes.
    pub routes: String,
    /// The enabled.
    pub enabled: bool,
    /// The status.
    pub status: String,
    /// The error.
    pub error: Option<String>,
    /// The created at.
    pub created_at: DateTime,
    /// The updated at.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
