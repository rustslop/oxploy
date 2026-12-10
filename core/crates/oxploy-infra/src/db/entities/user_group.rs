//! A group of an organization that holds permissions and capabilities (IAM-032).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Group model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "user_group")]
pub struct Model {
    /// Unique group ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization the group belongs to.
    pub organization_id: String,
    /// Group name, unique in its organization.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Whether every member of the organization is in the group, listed or not.
    pub is_everyone: bool,
    /// Granted permissions, a JSON array of `"resource:action"` strings.
    pub permissions: Json,
    /// Granted capabilities, a JSON array of `"resource.capability"` strings.
    pub capabilities: Json,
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

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
