//! Maps to: dokploy/packages/server/src/db/schema/Organization.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Organization (tenant) model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "organization")]
pub struct Model {
    /// Unique organization ID (nanoid).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization display name.
    pub name: String,
    /// URL slug (unique).
    pub slug: Option<String>,
    /// Logo URL.
    pub logo: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Metadata (JSON string).
    pub metadata: Option<String>,
    /// Owner user ID.
    pub owner_id: String,
    /// Default role name for new invitations (upstream 0182).
    pub default_role: Option<String>,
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

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Owner.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
