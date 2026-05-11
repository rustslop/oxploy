//! Maps to: dokploy/packages/server/src/db/schema/GitProvider.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;
use super::enums::GitProviderType;

/// Git provider configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "git_provider")]
pub struct Model {
    /// Unique git provider ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "gitProviderId")]
    pub git_provider_id: String,
    /// Provider display name.
    pub name: String,
    /// Provider type (github, gitlab, bitbucket, gitea).
    pub provider_type: GitProviderType,
    /// Creation timestamp (stored as text in Dokploy).
    pub created_at: String,
    /// Organization this provider belongs to.
    pub organization_id: String,
    /// User ID who created this provider.
    pub user_id: String,
    /// Whether the provider is shared with the organization.
    pub shared_with_organization: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::User.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
