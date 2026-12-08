//! Durable SAML 2.0 assertion/response replay cache entry (P14.S06, IAM-017).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Consumed SAML `ResponseId` or `AssertionId` retained until its expiration deadline.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "saml_replay_entry")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "cache_key")]
    pub cache_key: String,
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    #[sea_orm(column_name = "expires_at")]
    pub expires_at: DateTime,
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(clippy::empty_enums)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
