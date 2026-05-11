//! Application entity.

use sea_orm::entity::prelude::*;

/// Application (service) model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "applications")]
pub struct Model {
    /// Unique application ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Application name.
    pub name: String,
    /// Application description.
    pub description: Option<String>,
    /// Project this application belongs to.
    pub project_id: String,
    /// Server this application is deployed to.
    pub server_id: Option<String>,
    /// Build type (dockerfile, nixpacks, etc.).
    pub build_type: String,
    /// Source type (github, gitlab, docker, etc.).
    pub source_type: String,
    /// Current application status.
    pub app_status: String,
    /// Repository URL.
    pub repo_url: Option<String>,
    /// Git branch.
    pub branch: Option<String>,
    /// Dockerfile path within repo.
    pub dockerfile_path: Option<String>,
    /// Build output path.
    pub build_path: Option<String>,
    /// Docker image name (for pre-built images).
    pub image_name: Option<String>,
    /// Environment variables (JSON object).
    pub env_vars: Option<Json>,
    /// Build environment variables (JSON object).
    pub build_env_vars: Option<Json>,
    /// Container registry ID.
    pub registry_id: Option<String>,
    /// Git provider ID.
    pub git_provider_id: Option<String>,
    /// Repository ID from the git provider.
    pub git_provider_repo_id: Option<String>,
    /// Auto-deploy on push.
    pub auto_deploy: bool,
    /// Auto-preview deployments.
    pub preview_deployments: bool,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::project::Entity",
        from = "Column::ProjectId",
        to = "super::project::Column::Id"
    )]
    Project,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::Id"
    )]
    Server,
}

impl ActiveModelBehavior for ActiveModel {}
