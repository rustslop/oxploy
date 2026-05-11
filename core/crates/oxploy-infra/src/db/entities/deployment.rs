//! Deployment entity.

use sea_orm::entity::prelude::*;

/// Individual deployment record.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "deployments")]
pub struct Model {
    /// Unique deployment ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Application this deployment belongs to.
    pub application_id: String,
    /// Deployment status.
    pub status: String,
    /// Log file path.
    pub log_path: Option<String>,
    /// Docker image built/used.
    pub image_name: Option<String>,
    /// Git tag or version.
    pub tag: Option<String>,
    /// Commit hash.
    pub commit_hash: Option<String>,
    /// Commit message.
    pub commit_message: Option<String>,
    /// Build type used for this deployment.
    pub build_type: Option<String>,
    /// Source type for this deployment.
    pub source_type: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
    /// Deployment finished timestamp.
    pub finished_at: Option<DateTime>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::Id"
    )]
    Application,
}

impl ActiveModelBehavior for ActiveModel {}
