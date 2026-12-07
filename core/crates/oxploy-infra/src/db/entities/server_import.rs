//! The `server_import` table: one row per import an instance was asked to
//! take, from the check that answers the other instance until the import
//! ends (SRV-022, P11.S09).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// An import an instance was asked to take.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server_import")]
pub struct Model {
    /// The id the check gave the export.
    #[sea_orm(primary_key, auto_increment = false, column_name = "exportId")]
    pub export_id: String,
    /// The server the export is of.
    #[sea_orm(column_name = "serverId")]
    pub server_id: String,
    /// The organization on this instance the server is imported into.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// The instance that exports the server, as its bundle names it.
    #[sea_orm(column_name = "sourceUrl")]
    pub source_url: Option<String>,
    /// The public half of the key pair made for the server, an OpenSSH line.
    #[sea_orm(column_name = "publicKey")]
    pub public_key: String,
    /// The private half, stored `enc:`-encrypted.
    #[sea_orm(column_name = "privateKey")]
    pub private_key: String,
    /// The one-time key the bundle is encrypted with, stored `enc:`-encrypted;
    /// blank once the bundle was read.
    #[sea_orm(column_name = "importKey")]
    pub import_key: String,
    /// `checked`, `importing`, `claimed` or `failed`.
    pub status: String,
    /// Why the import failed.
    pub error: Option<String>,
    /// When the check answered, in seconds since the epoch.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: i64,
    /// After when the bundle is no longer taken, in seconds since the epoch.
    #[sea_orm(column_name = "expiresAt")]
    pub expires_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
