//! Environment entity.

use sea_orm::entity::prelude::*;

/// Environment (group of env vars) within a project.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "environments")]
pub struct Model {
    /// Unique environment ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Environment name (e.g., "production", "staging").
    pub name: String,
    /// Project this environment belongs to.
    pub project_id: String,
    /// Description.
    pub description: Option<String>,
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
}

impl Related<super::project::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Project.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
