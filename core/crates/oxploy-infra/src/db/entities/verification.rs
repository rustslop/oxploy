//! Maps to: dokploy/packages/server/src/db/schema/account.ts (verification table)

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Verification token model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "verification")]
pub struct Model {
    /// Unique verification ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Identifier (e.g. email address or phone number).
    pub identifier: String,
    /// Token value.
    pub value: String,
    /// When the token expires.
    #[sea_orm(column_name = "expires_at")]
    pub expires_at: DateTime,
    /// Creation timestamp.
    #[sea_orm(column_name = "created_at")]
    pub created_at: Option<DateTime>,
    /// Last update timestamp.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: Option<DateTime>,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
