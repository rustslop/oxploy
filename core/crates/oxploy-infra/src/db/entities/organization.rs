//! Organization entity.

use sea_orm::entity::prelude::*;

/// Organization (tenant) model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "organizations")]
pub struct Model {
    /// Unique organization ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization name.
    pub name: String,
    /// Owner user ID.
    pub owner_id: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::OwnerId",
        to = "super::user::Column::Id"
    )]
    Owner,
}

impl ActiveModelBehavior for ActiveModel {}
