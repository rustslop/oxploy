//! Maps to: dokploy/packages/server/src/db/schema/dns-provider.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::DnsProviderType;

/// DNS provider credentials for automated certificate issuance.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "dns_provider")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "dnsProviderId")]
    pub dns_provider_id: String,
    pub name: String,
    pub provider_type: DnsProviderType,
    /// Provider-specific credentials, e.g. `{ dnsApiToken }` (cloudflare) or
    /// `{ awsAccessKey, awsSecretKey, awsRegion }` (route53).
    pub config: Json,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// When the zones of the provider were last read into `dns_provider_zone`
    /// (P09.S08). `None` until the first sync.
    pub zones_synced_at: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
