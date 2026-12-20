//! The npm_upstream_cache table (P22).

use sea_orm::entity::prelude::*;

/// One row of npm_upstream_cache.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "npm_upstream_cache")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The package name.
    pub package_name: String,
    /// The version.
    pub version: String,
    /// The manifest.
    pub manifest: Option<String>,
    /// The tarball path.
    pub tarball_path: Option<String>,
    /// The etag.
    pub etag: Option<String>,
    /// The integrity.
    pub integrity: Option<String>,
    /// The shasum.
    pub shasum: Option<String>,
    /// The pinned.
    pub pinned: bool,
    /// The tarball size.
    pub tarball_size: i64,
    /// The last validated at.
    pub last_validated_at: Option<DateTime>,
    /// The created at.
    pub created_at: DateTime,
    /// The updated at.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
