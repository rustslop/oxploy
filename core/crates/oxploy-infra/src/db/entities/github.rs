//! Maps to: dokploy/packages/server/src/db/schema/Github.ts

#![allow(missing_docs)]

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
    /// GitHub Enterprise API base URL (upstream 0179).
    #[sea_orm(column_name = "githubUrl")]
    pub github_url: String,
    /// What the App may do, as GitHub last reported it: a JSON object of
    /// permission to level (P10.S02, GIT-016).
    #[sea_orm(column_name = "githubAppPermissions")]
    pub github_app_permissions: Option<String>,
    /// The events the App is subscribed to, as GitHub last reported them: a
    /// JSON array.
    #[sea_orm(column_name = "githubAppEvents")]
    pub github_app_events: Option<String>,
    /// The permissions Oxploy needs that the App lacks: a JSON array of
    /// `permission: level`. Empty when the App has them all.
    #[sea_orm(column_name = "githubMissingPermissions")]
    pub github_missing_permissions: Option<String>,
    /// When the permissions were last read from GitHub (RFC 3339).
    #[sea_orm(column_name = "githubPermissionsSyncedAt")]
    pub github_permissions_synced_at: Option<String>,
    /// Why the last reading failed, in GitHub's words, when it did.
    #[sea_orm(column_name = "githubPermissionsSyncError")]
    pub github_permissions_sync_error: Option<String>,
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
