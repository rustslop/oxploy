//! Maps to: dokploy/packages/server/src/db/schema/account.ts (twoFactor table)

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Two-factor authentication model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "two_factor")]
pub struct Model {
    /// Unique 2FA record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// TOTP secret (base32 encoded).
    pub secret: String,
    /// Recovery codes (stored as text, comma or JSON separated).
    #[sea_orm(column_name = "backup_codes")]
    pub backup_codes: String,
    /// Reference to the owning user.
    #[sea_orm(column_name = "user_id")]
    pub user_id: String,
    /// Whether the TOTP setup has been verified (upstream 0173).
    pub verified: bool,
    /// Consecutive failed verifications, for lockout (upstream 0173).
    pub failed_verification_count: i32,
    /// Lockout deadline after repeated failures (upstream 0173).
    pub locked_until: Option<DateTime>,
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
