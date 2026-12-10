//! Encrypted per-provider social OAuth settings (IAM-015).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Persisted configuration for one built-in social OAuth provider.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "oauth_provider_setting")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Canonical lowercase provider slug (unique).
    pub provider: String,
    /// Whether this provider is enabled for sign-in.
    pub enabled: bool,
    /// AES-256-GCM encrypted (`enc:...`) JSON of `oxploy_domain::oauth::OAuthProviderConfig`.
    pub config_encrypted: String,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(clippy::empty_enums)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
