//! Maps to: dokploy/packages/server/src/db/schema/GitProvider.ts

#![allow(missing_docs)]

use super::enums::GitProviderType;
use sea_orm::entity::prelude::*;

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
    /// Why the provider is broken, when it is: its GitLab or Gitea account
    /// has a token that expired and its host would not give a new one
    /// (P10.S03). It holds no credential.
    #[sea_orm(column_name = "brokenReason")]
    pub broken_reason: Option<String>,
    /// When the provider was marked broken (RFC 3339).
    #[sea_orm(column_name = "brokenAt")]
    pub broken_at: Option<String>,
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
