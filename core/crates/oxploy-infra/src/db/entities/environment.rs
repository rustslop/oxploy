//! Maps to: dokploy/packages/server/src/db/schema/Environment.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Environment within a project.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "environment")]
pub struct Model {
    /// Unique environment ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "environmentId")]
    pub environment_id: String,
    /// Environment name (e.g., "production", "staging").
    pub name: String,
    /// Environment description.
    pub description: Option<String>,
    /// Creation timestamp (stored as text in Dokploy).
    pub created_at: String,
    /// Environment variables (JSON string).
    pub env: String,
    /// Project this environment belongs to.
    pub project_id: String,
    /// Whether this is the default environment for the project.
    pub is_default: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::project::Entity",
        from = "Column::ProjectId",
        to = "super::project::Column::ProjectId"
    )]
    Project,
}

impl Related<super::project::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Project.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
