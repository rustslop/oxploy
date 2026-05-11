//! Compose entity.

use sea_orm::entity::prelude::*;

/// Docker Compose service model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "composes")]
pub struct Model {
    /// Unique compose ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Compose service name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Project this compose belongs to.
    pub project_id: String,
    /// Server this compose is deployed to.
    pub server_id: Option<String>,
    /// Source type (github, gitlab, raw, etc.).
    pub compose_source_type: String,
    /// Current compose status.
    pub compose_status: String,
    /// Repository URL.
    pub repo_url: Option<String>,
    /// Git branch.
    pub branch: Option<String>,
    /// Raw compose file content.
    pub compose_content: Option<String>,
    /// Compose file path in repo.
    pub compose_path: Option<String>,
    /// Git provider ID.
    pub git_provider_id: Option<String>,
    /// Auto-deploy on push.
    pub auto_deploy: bool,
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
