//! A zone a DNS provider's token can reach, as a zone sync read it (P09.S08).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "dns_provider_zone")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "zone_id")]
    pub zone_id: String,
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    /// The zone's id at the provider.
    #[sea_orm(column_name = "provider_zone_id")]
    pub provider_zone_id: String,
    /// The zone's name, in lowercase and without a trailing dot.
    pub name: String,
    #[sea_orm(column_name = "account_id")]
    pub account_id: Option<String>,
    #[sea_orm(column_name = "account_name")]
    pub account_name: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::dns_provider::Entity",
        from = "Column::ProviderId",
        to = "super::dns_provider::Column::DnsProviderId"
    )]
    DnsProvider,
    #[sea_orm(has_many = "super::managed_dns_record::Entity")]
    ManagedDnsRecord,
}

impl Related<super::dns_provider::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::DnsProvider.def()
    }
}

impl Related<super::managed_dns_record::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ManagedDnsRecord.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
