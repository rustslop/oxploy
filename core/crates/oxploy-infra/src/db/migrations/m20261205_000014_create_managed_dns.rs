//! Managed DNS (P09.S08): the zones a DNS provider's token can reach and the
//! records Oxploy made in them.
//!
//! `dns_provider_zone` is what a zone sync found at the provider. A domain
//! whose host falls in a stored zone gets its record there when it is saved
//! (`managed_dns_record`), and each domain row that uses the record has one
//! row in `managed_dns_record_reference`. The record goes when its last
//! reference does, and only when Oxploy created it: `owned` is false for a
//! record that was already there when the domain was saved, which is only
//! referenced and never changed or removed.
//!
//! A reference follows its domain row, and a record its zone and its
//! provider, so nothing can be left behind by a delete that forgot them.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(DnsProvider::Table)
                    .add_column(ColumnDef::new(DnsProvider::ZonesSyncedAt).text().null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(DnsProviderZone::Table)
                    .col(ColumnDef::new(DnsProviderZone::ZoneId).text().not_null().primary_key())
                    .col(ColumnDef::new(DnsProviderZone::ProviderId).text().not_null())
                    .col(ColumnDef::new(DnsProviderZone::ProviderZoneId).text().not_null())
                    .col(ColumnDef::new(DnsProviderZone::Name).text().not_null())
                    .col(ColumnDef::new(DnsProviderZone::AccountId).text().null())
                    .col(ColumnDef::new(DnsProviderZone::AccountName).text().null())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_dns_provider_zone_provider")
                            .from(DnsProviderZone::Table, DnsProviderZone::ProviderId)
                            .to(DnsProvider::Table, Alias::new("dnsProviderId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_dns_provider_zone_provider")
                    .table(DnsProviderZone::Table)
                    .col(DnsProviderZone::ProviderId)
                    .col(DnsProviderZone::ProviderZoneId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ManagedDnsRecord::Table)
                    .col(ColumnDef::new(ManagedDnsRecord::RecordId).text().not_null().primary_key())
                    .col(ColumnDef::new(ManagedDnsRecord::ProviderId).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::ZoneId).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::ProviderRecordId).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::RecordType).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::Name).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::Content).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::Owned).boolean().not_null())
                    .col(ColumnDef::new(ManagedDnsRecord::CreatedAt).text().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_managed_dns_record_zone")
                            .from(ManagedDnsRecord::Table, ManagedDnsRecord::ZoneId)
                            .to(DnsProviderZone::Table, DnsProviderZone::ZoneId)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_managed_dns_record_provider_record")
                    .table(ManagedDnsRecord::Table)
                    .col(ManagedDnsRecord::ZoneId)
                    .col(ManagedDnsRecord::ProviderRecordId)
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_managed_dns_record_name")
                    .table(ManagedDnsRecord::Table)
                    .col(ManagedDnsRecord::Name)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ManagedDnsRecordReference::Table)
                    .col(
                        ColumnDef::new(ManagedDnsRecordReference::ReferenceId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ManagedDnsRecordReference::RecordId).text().not_null())
                    .col(ColumnDef::new(ManagedDnsRecordReference::DomainId).text().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_managed_dns_record_reference_record")
                            .from(
                                ManagedDnsRecordReference::Table,
                                ManagedDnsRecordReference::RecordId,
                            )
                            .to(ManagedDnsRecord::Table, ManagedDnsRecord::RecordId)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_managed_dns_record_reference_domain")
                            .from(
                                ManagedDnsRecordReference::Table,
                                ManagedDnsRecordReference::DomainId,
                            )
                            .to(Domain::Table, Alias::new("domainId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_managed_dns_record_reference_domain")
                    .table(ManagedDnsRecordReference::Table)
                    .col(ManagedDnsRecordReference::RecordId)
                    .col(ManagedDnsRecordReference::DomainId)
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ManagedDnsRecordReference::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(ManagedDnsRecord::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(DnsProviderZone::Table).to_owned()).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(DnsProvider::Table)
                    .drop_column(DnsProvider::ZonesSyncedAt)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum DnsProvider {
    Table,
    ZonesSyncedAt,
}

#[derive(DeriveIden)]
enum DnsProviderZone {
    Table,
    ZoneId,
    ProviderId,
    ProviderZoneId,
    Name,
    AccountId,
    AccountName,
}

#[derive(DeriveIden)]
enum ManagedDnsRecord {
    Table,
    RecordId,
    ProviderId,
    ZoneId,
    ProviderRecordId,
    RecordType,
    Name,
    Content,
    Owned,
    CreatedAt,
}

#[derive(DeriveIden)]
enum ManagedDnsRecordReference {
    Table,
    ReferenceId,
    RecordId,
    DomainId,
}

#[derive(DeriveIden)]
enum Domain {
    Table,
}
