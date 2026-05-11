//! Certificate entity.

use sea_orm::entity::prelude::*;

/// TLS certificate model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "certificates")]
pub struct Model {
    /// Unique certificate ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Associated domain ID.
    pub domain_id: Option<String>,
    /// Certificate type (letsencrypt, custom, none).
    pub certificate_type: String,
    /// Certificate PEM content.
    pub certificate_pem: Option<String>,
    /// Private key PEM content.
    pub private_key_pem: Option<String>,
    /// Expiration timestamp.
    pub expires_at: Option<DateTime>,
    /// Whether auto-renewal is enabled.
    pub auto_renew: bool,
    /// Certificate path on disk.
    pub cert_path: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::domain::Entity",
        from = "Column::DomainId",
        to = "super::domain::Column::Id"
    )]
    Domain,
}

impl ActiveModelBehavior for ActiveModel {}
