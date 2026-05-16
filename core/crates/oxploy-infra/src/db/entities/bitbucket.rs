//! Maps to: dokploy/packages/server/src/db/schema/Bitbucket.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Bitbucket configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "bitbucket")]
pub struct Model {
    /// Unique Bitbucket configuration ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "bitbucketId")]
    pub bitbucket_id: String,
    /// Bitbucket username.
    pub bitbucket_username: Option<String>,
    /// Bitbucket email address.
    pub bitbucket_email: Option<String>,
    /// Bitbucket app password.
    pub app_password: Option<String>,
    /// Bitbucket API token.
    pub api_token: Option<String>,
    /// Bitbucket workspace name.
    pub bitbucket_workspace_name: Option<String>,
    /// Associated git provider ID.
    pub git_provider_id: String,
    /// OAuth client ID.
    #[sea_orm(column_name = "client_id")]
    pub client_id: Option<String>,
    /// OAuth client secret.
    #[sea_orm(column_name = "client_secret")]
    pub client_secret: Option<String>,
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
