//! Project entity.

use sea_orm::entity::prelude::*;

/// Project grouping model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "projects")]
pub struct Model {
    /// Unique project ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Project name.
    pub name: String,
    /// Project description.
    pub description: Option<String>,
    /// Organization this project belongs to.
    pub organization_id: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
