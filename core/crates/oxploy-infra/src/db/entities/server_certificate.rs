//! A certificate of the internal CA of a server (DNS-009, P09.S10).
//!
//! One row is the CA of a server (`is_ca`), or a certificate that CA issued
//! for one resource of the server (P07.S03 issues one per database, as
//! `resource_kind` and `resource_id` name it). The CA is one per server and a
//! resource has one certificate: two unique indexes of the migration see to
//! it. The key of every row is stored `enc:`-encrypted under
//! `OXPLOY_DATA_KEY`, and the rows of a server go with the server.

use sea_orm::entity::prelude::*;

/// The CA of a server, or a certificate it issued.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server_certificate")]
pub struct Model {
    /// ULID, generated when the row is written.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The server the CA is for, or whose CA issued the certificate.
    pub server_id: String,
    /// Whether this is the CA itself.
    pub is_ca: bool,
    /// The kind of resource a certificate is for, as the caller that asked
    /// for it names it (`database`); `None` for the CA.
    pub resource_kind: Option<String>,
    /// The id of that resource; `None` for the CA.
    pub resource_id: Option<String>,
    /// The common name of the certificate.
    pub common_name: String,
    /// The subject alternative names, as they are written in the certificate:
    /// names and addresses; empty for the CA.
    pub subject_alternative_names: Json,
    /// The certificate, in PEM.
    pub certificate: String,
    /// The key of the certificate: `enc:` and its ciphertext under
    /// `OXPLOY_DATA_KEY`.
    pub private_key: String,
    /// When the certificate stops being valid.
    pub valid_until: TimeDateTimeWithTimeZone,
    /// When the certificate was issued.
    pub created_at: TimeDateTimeWithTimeZone,
}

/// The relations of a certificate.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    /// The server the CA is for, or whose CA issued the certificate.
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl Related<super::server::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Server.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
