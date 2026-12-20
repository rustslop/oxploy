//! The npm_package_version table (P22).

use sea_orm::entity::prelude::*;

/// One row of npm_package_version.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "npm_package_version")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The package name.
    pub package_name: String,
    /// The version.
    pub version: String,
    /// The manifest.
    pub manifest: String,
    /// The tarball path.
    pub tarball_path: String,
    /// The shasum.
    pub shasum: String,
    /// The integrity.
    pub integrity: String,
    /// The tarball size.
    pub tarball_size: i64,
    /// The deprecated.
    pub deprecated: Option<String>,
    /// The published by.
    pub published_by: Option<String>,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
