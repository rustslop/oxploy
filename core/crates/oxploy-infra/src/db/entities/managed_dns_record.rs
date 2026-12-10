//! A DNS record Oxploy keeps for the domains that use its host (P09.S08).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "managed_dns_record")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "record_id")]
    pub record_id: String,
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    #[sea_orm(column_name = "zone_id")]
    pub zone_id: String,
    /// The record's id at the provider.
    #[sea_orm(column_name = "provider_record_id")]
    pub provider_record_id: String,
    /// `A`, `AAAA` or `CNAME`.
    #[sea_orm(column_name = "record_type")]
    pub record_type: String,
    /// The host the record answers for, in lowercase and without a trailing dot.
    pub name: String,
    /// What the record points at.
    pub content: String,
    /// Whether Oxploy created the record and may still change or delete it.
    /// False for one that was already there when a domain needed it.
    pub owned: bool,
    /// The server whose SSH this record carries to its Cloudflare Tunnel
    /// (DNS-015): a `CNAME` at `<tunnel id>.cfargotunnel.com`. `None` for the
    /// record of a saved domain.
    pub server_id: Option<String>,
    /// When the record was first tracked, as RFC 3339 text.
    pub created_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::dns_provider::Entity",
        from = "Column::ProviderId",
        to = "super::dns_provider::Column::DnsProviderId"
    )]
    DnsProvider,
    #[sea_orm(
        belongs_to = "super::dns_provider_zone::Entity",
        from = "Column::ZoneId",
        to = "super::dns_provider_zone::Column::ZoneId"
    )]
    DnsProviderZone,
    #[sea_orm(has_many = "super::managed_dns_record_reference::Entity")]
    ManagedDnsRecordReference,
}

impl Related<super::dns_provider_zone::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::DnsProviderZone.def()
    }
}

impl Related<super::managed_dns_record_reference::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ManagedDnsRecordReference.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
