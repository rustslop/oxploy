//! Maps to: dokploy/packages/server/src/db/schema/Github.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// GitHub App configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "github")]
pub struct Model {
    /// Unique GitHub configuration ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "githubId")]
    pub github_id: String,
    /// GitHub App name.
    pub github_app_name: Option<String>,
    /// GitHub App ID.
    pub github_app_id: Option<i32>,
    /// GitHub OAuth client ID.
    pub github_client_id: Option<String>,
    /// GitHub OAuth client secret.
    pub github_client_secret: Option<String>,
    /// GitHub installation ID.
    pub github_installation_id: Option<String>,
    /// GitHub App private key (PEM).
    pub github_private_key: Option<String>,
    /// GitHub webhook secret.
    pub github_webhook_secret: Option<String>,
    /// Associated git provider ID.
    pub git_provider_id: String,
    /// OAuth access token.
    pub access_token: Option<String>,
    /// OAuth refresh token.
    pub refresh_token: Option<String>,
    /// OAuth redirect URI.
    #[sea_orm(column_name = "redirect_uri")]
    pub redirect_uri: Option<String>,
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
