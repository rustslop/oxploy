//! Maps to: dokploy/packages/server/src/db/schema/account.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Account model (stores auth provider credentials and password).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "account")]
pub struct Model {
    /// Unique account ID (nanoid).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Account identifier (nanoid).
    #[sea_orm(column_name = "account_id")]
    pub account_id: String,
    /// Auth provider identifier.
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    /// Reference to the owning user.
    #[sea_orm(column_name = "user_id")]
    pub user_id: String,
    /// OAuth access token.
    #[sea_orm(column_name = "access_token")]
    pub access_token: Option<String>,
    /// OAuth refresh token.
    #[sea_orm(column_name = "refresh_token")]
    pub refresh_token: Option<String>,
    /// OAuth ID token.
    #[sea_orm(column_name = "id_token")]
    pub id_token: Option<String>,
    /// When the access token expires.
    #[sea_orm(column_name = "access_token_expires_at")]
    pub access_token_expires_at: Option<DateTime>,
    /// When the refresh token expires.
    #[sea_orm(column_name = "refresh_token_expires_at")]
    pub refresh_token_expires_at: Option<DateTime>,
    /// OAuth scope.
    pub scope: Option<String>,
    /// Password hash (argon2id).
    pub password: Option<String>,
    /// Whether 2FA is enabled for this account.
    #[sea_orm(column_name = "is2FAEnabled")]
    pub is2fa_enabled: bool,
    /// Creation timestamp.
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: DateTime,
    /// Password reset token.
    #[sea_orm(column_name = "resetPasswordToken")]
    pub reset_password_token: Option<String>,
    /// When the password reset token expires.
    #[sea_orm(column_name = "resetPasswordExpiresAt")]
    pub reset_password_expires_at: Option<String>,
    /// Email confirmation token.
    #[sea_orm(column_name = "confirmationToken")]
    pub confirmation_token: Option<String>,
    /// When the confirmation token expires.
    #[sea_orm(column_name = "confirmationExpiresAt")]
    pub confirmation_expires_at: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl ActiveModelBehavior for ActiveModel {}
