//! Maps to: no upstream table (P05.S13, BLD-021)
//!
//! One row is a build as its own resource; see the migration that creates
//! the table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A build: what a run builds, how the result is tagged and where it goes.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "build")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "buildId")]
    pub build_id: String,
    #[sea_orm(unique)]
    pub name: String,
    pub description: Option<String>,
    /// The environment the build belongs to, and with it the project.
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    /// The server a run builds on; `None` is the one Oxploy runs on.
    #[sea_orm(column_name = "buildServerId")]
    pub build_server_id: Option<String>,
    /// The builder a run builds on, which is a server or a cloud instance
    /// that exists for one run (BLD-022). Not both this and `build_server_id`.
    #[sea_orm(column_name = "builderId")]
    pub builder_id: Option<String>,
    #[sea_orm(column_name = "registryId")]
    pub registry_id: Option<String>,
    /// The image name, when the build's name is not used as one.
    #[sea_orm(column_name = "imageName")]
    pub image_name: Option<String>,
    /// A `BuildSpec`: the source and the builder.
    pub config: Json,
    /// The postfix of every tag.
    #[sea_orm(column_name = "imageTag")]
    pub image_tag: Option<String>,
    #[sea_orm(column_name = "includeVersionTags")]
    pub include_version_tags: bool,
    #[sea_orm(column_name = "includeLatestTag")]
    pub include_latest_tag: bool,
    #[sea_orm(column_name = "includeCommitTag")]
    pub include_commit_tag: bool,
    #[sea_orm(column_name = "versionMajor")]
    pub version_major: i64,
    #[sea_orm(column_name = "versionMinor")]
    pub version_minor: i64,
    #[sea_orm(column_name = "versionPatch")]
    pub version_patch: i64,
    #[sea_orm(column_name = "autoIncrement")]
    pub auto_increment: bool,
    /// The platforms of a multi-platform build, as `linux/amd64`.
    pub platforms: Option<Json>,
    /// The version of the last run that ended well, as `1.2.3`.
    #[sea_orm(column_name = "latestVersion")]
    pub latest_version: Option<String>,
    /// The full reference of that version's image.
    #[sea_orm(column_name = "latestImage")]
    pub latest_image: Option<String>,
    /// The commit that version built.
    #[sea_orm(column_name = "latestCommit")]
    pub latest_commit: Option<String>,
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
