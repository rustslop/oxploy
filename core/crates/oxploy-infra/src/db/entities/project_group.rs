//! The project_group table (P22).

use sea_orm::entity::prelude::*;

/// One row of project_group.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "project_group")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The project id.
    pub project_id: String,
    /// The name.
    pub name: String,
    /// The repository url.
    pub repository_url: Option<String>,
    /// The branch.
    pub branch: Option<String>,
    /// The build path.
    pub build_path: Option<String>,
    /// The created at.
    pub created_at: DateTime,
    /// The updated at.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
