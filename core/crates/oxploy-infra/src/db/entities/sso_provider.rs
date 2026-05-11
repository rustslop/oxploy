//! Maps to: dokploy/packages/server/src/db/schema/sso.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// SSO provider model (OIDC and SAML).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sso_provider")]
pub struct Model {
    /// Unique SSO provider ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// OIDC/SAML issuer URL.
    pub issuer: String,
    /// OIDC configuration (JSON string).
    #[sea_orm(column_name = "oidc_config")]
    pub oidc_config: Option<String>,
    /// SAML configuration (JSON string).
    #[sea_orm(column_name = "saml_config")]
    pub saml_config: Option<String>,
    /// Provider identifier (unique).
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    /// Reference to the owning user.
    #[sea_orm(column_name = "user_id")]
    pub user_id: Option<String>,
    /// Reference to the owning organization.
    #[sea_orm(column_name = "organization_id")]
    pub organization_id: Option<String>,
    /// Authorized domain for this SSO provider.
    pub domain: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
