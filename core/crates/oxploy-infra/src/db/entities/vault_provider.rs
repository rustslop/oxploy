//! Maps to: dokploy/packages/server/src/db/schema/vault-provider.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::VaultProviderType;

/// Vault / secrets-manager provider credentials.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "vault_provider")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "vaultProviderId")]
    pub vault_provider_id: String,
    pub name: String,
    pub provider_type: VaultProviderType,
    /// Provider-specific configuration (endpoint, tokens, project refs).
    pub config: Json,
    /// Compose services assigned to this provider.
    pub assignments: Json,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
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
