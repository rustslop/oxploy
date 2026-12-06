//! Maps to: dokploy/packages/server/src/db/schema/forward-auth.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::CertificateType;

/// Per-server forward-auth (auth proxy) settings (cloud-gated feature).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "forward_auth_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "forwardAuthSettingsId")]
    pub forward_auth_settings_id: String,
    #[sea_orm(column_name = "authDomain")]
    pub auth_domain: String,
    #[sea_orm(column_name = "baseDomain")]
    pub base_domain: String,
    pub https: bool,
    pub certificate_type: CertificateType,
    #[sea_orm(column_name = "customCertResolver")]
    pub custom_cert_resolver: Option<String>,
    /// The uploaded certificate the auth domain is served with, by the id of
    /// its row, when `certificate_type` is `custom` and it names one
    /// (PRX-027). Caddy serves an uploaded certificate only to a site that
    /// names it.
    pub certificate_id: Option<String>,
    #[sea_orm(column_name = "providerId")]
    pub provider_id: Option<String>,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::sso_provider::Entity",
        from = "Column::ProviderId",
        to = "super::sso_provider::Column::ProviderId"
    )]
    SsoProvider,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl ActiveModelBehavior for ActiveModel {}
