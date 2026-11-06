//! Oxploy's own table (migration m20250907_000005_create_custom_role).
//!
//! Upstream keeps its custom-role schema inside source-available code we
//! do not read; the feature is built from public behaviour and our own
//! RBAC (decision D-12), so nothing here maps to an upstream file.

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Custom organization role model with granular permissions.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "custom_role")]
pub struct Model {
    /// Unique role ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization this role belongs to.
    pub organization_id: String,
    /// Human-readable role name.
    pub name: String,
    /// Optional role description.
    pub description: Option<String>,
    /// Granted permissions in `"resource_type:action"` format, stored as JSON array.
    pub permissions: Json,
    /// ISO 8601 creation timestamp.
    pub created_at: DateTime,
    /// ISO 8601 last update timestamp.
    pub updated_at: Option<DateTime>,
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

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
