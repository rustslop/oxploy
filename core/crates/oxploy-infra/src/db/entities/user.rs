//! User entity.

use sea_orm::entity::prelude::*;

/// Database model for users.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "users")]
pub struct Model {
    /// Unique user ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// User email address.
    #[sea_orm(unique)]
    pub email: String,
    /// Argon2id password hash.
    pub password_hash: String,
    /// Whether this user is a platform administrator.
    pub is_admin: bool,
    /// Whether two-factor authentication is enabled.
    pub two_factor_enabled: bool,
    /// TOTP secret (base32 encoded).
    pub two_factor_secret: Option<String>,
    /// Recovery codes (JSON array of hashed codes).
    pub recovery_codes: Option<Json>,
    /// Avatar URL.
    pub avatar_url: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
    /// Last login timestamp.
    pub last_login: Option<DateTime>,
    /// First name.
    pub first_name: Option<String>,
    /// Last name.
    pub last_name: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
