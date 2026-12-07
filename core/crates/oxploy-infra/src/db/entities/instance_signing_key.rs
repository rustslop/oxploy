//! The `instance_signing_key` table: the key pair an instance signs what it
//! hands to another instance with (SRV-022, P11.S09).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The signing key pair of an instance.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "instance_signing_key")]
pub struct Model {
    /// Always `default`: an instance has one key pair.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The public half, base64.
    #[sea_orm(column_name = "publicKey")]
    pub public_key: String,
    /// The private half as PKCS#8, base64, stored `enc:`-encrypted.
    #[sea_orm(column_name = "privateKey")]
    pub private_key: String,
    /// When the key pair was made, in seconds since the epoch.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
