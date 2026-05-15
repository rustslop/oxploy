//! Maps to: dokploy/packages/server/src/db/schema/Gitlab.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// GitLab OAuth configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "gitlab")]
pub struct Model {
    /// Unique GitLab configuration ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "gitlabId")]
    pub gitlab_id: String,
    /// GitLab instance URL.
    pub gitlab_url: String,
    /// GitLab internal URL (for internal network access).
    pub gitlab_internal_url: Option<String>,
    /// OAuth application ID.
    #[sea_orm(column_name = "application_id")]
    pub application_id: Option<String>,
    /// OAuth redirect URI.
    #[sea_orm(column_name = "redirect_uri")]
    pub redirect_uri: Option<String>,
    /// OAuth client secret.
    pub secret: Option<String>,
    /// OAuth access token.
    pub access_token: Option<String>,
    /// OAuth refresh token.
    pub refresh_token: Option<String>,
    /// GitLab group name.
    pub group_name: Option<String>,
    /// Token expiration timestamp (epoch seconds).
    pub expires_at: Option<i32>,
    /// Associated git provider ID.
    pub git_provider_id: String,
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
