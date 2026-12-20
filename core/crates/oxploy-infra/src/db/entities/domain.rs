//! Maps to: dokploy/packages/server/src/db/schema/domains.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{CertificateType, DomainType};

/// Domain routing configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "domain")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "domainId")]
    pub domain_id: String,
    pub host: String,
    pub https: bool,
    pub port: Option<i32>,
    pub custom_entrypoint: Option<String>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub domain_type: Option<DomainType>,
    pub unique_config_key: Option<i32>,
    pub created_at: String,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    pub custom_cert_resolver: Option<String>,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "previewDeploymentId")]
    pub preview_deployment_id: Option<String>,
    pub certificate_type: CertificateType,
    pub internal_path: Option<String>,
    pub strip_path: bool,
    pub middlewares: Option<Json>,
    /// Whether the domain routes traffic (upstream 0183).
    pub enabled: bool,
    /// Whether the forward-auth hook applies (upstream 0170).
    #[sea_orm(column_name = "forwardAuthEnabled")]
    pub forward_auth_enabled: bool,
    /// Whether the domain is the primary one of its application, to which
    /// every other domain of it sends its requests (DOM-018).
    pub is_primary: bool,
    /// The uploaded certificate the domain is served with, by the id of its
    /// row, when `certificate_type` is `custom` and it names one (PRX-023).
    /// Caddy serves an uploaded certificate only to a domain that names it.
    pub certificate_id: Option<String>,
    /// How traffic reaches the app (P25.S04): `direct`, `tunnel` or
    /// `connector` (`oxploy_domain::delivery`).
    pub delivery_profile: String,
    /// The connector kind for the `connector` profile
    /// (`cloudflare_tunnel`, `tailscale`, `ngrok`, `custom`).
    pub delivery_connector: Option<String>,
    /// The upstream URL of a `custom` connector.
    pub delivery_upstream: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
    #[sea_orm(
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
    #[sea_orm(
        belongs_to = "super::preview_deployment::Entity",
        from = "Column::PreviewDeploymentId",
        to = "super::preview_deployment::Column::PreviewDeploymentId"
    )]
    PreviewDeployment,
}

impl ActiveModelBehavior for ActiveModel {}
