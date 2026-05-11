//! Maps to: dokploy/packages/server/src/db/schema/Gitea.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Gitea OAuth configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "gitea")]
pub struct Model {
    /// Unique Gitea configuration ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "giteaId")]
    pub gitea_id: String,
    /// Gitea instance URL.
    pub gitea_url: String,
    /// Gitea internal URL (for internal network access).
    pub gitea_internal_url: Option<String>,
    /// OAuth redirect URI.
    #[sea_orm(column_name = "redirect_uri")]
    pub redirect_uri: Option<String>,
    /// OAuth client ID.
    #[sea_orm(column_name = "client_id")]
    pub client_id: Option<String>,
    /// OAuth client secret.
    #[sea_orm(column_name = "client_secret")]
    pub client_secret: Option<String>,
    /// Associated git provider ID.
    pub git_provider_id: String,
    /// OAuth access token.
    pub access_token: Option<String>,
    /// OAuth refresh token.
    pub refresh_token: Option<String>,
    /// Token expiration timestamp (epoch seconds).
    pub expires_at: Option<i32>,
    /// OAuth scopes.
    pub scopes: Option<String>,
    /// Last authentication timestamp (epoch seconds).
    pub last_authenticated_at: Option<i32>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::git_provider::Entity",
        from = "Column::GitProviderId",
        to = "super::git_provider::Column::GitProviderId"
    )]
    GitProvider,
}

impl Related<super::git_provider::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::GitProvider.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
