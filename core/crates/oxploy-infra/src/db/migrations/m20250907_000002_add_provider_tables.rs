//! Maps to: dokploy/packages/server/src/db/schema/dns-provider.ts,
//!          dokploy/packages/server/src/db/schema/vault-provider.ts
//!
//! Mirrors upstream drizzle migrations 0185_needy_kingpin (+0189_wooden_nextwave,
//! +0191_cool_christian_walker) and 0181_dashing_havok (+0184_wonderful_absorbing_man,
//! +0188_volatile_piledriver) as single folded migrations (batch B of the
//! schema-parity plan): the `dns_provider` / `vault_provider` tables and their
//! `dns_provider_type` / `vault_provider_type` enums.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── provider type enums (upstream 0185 + 0189 + 0191 / 0181 + 0184 + 0188) ──
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"dns_provider_type\" AS ENUM \
                 ('cloudflare', 'route53', 'porkbun', 'infomaniak')",
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"vault_provider_type\" AS ENUM \
                 ('hashicorp', 'infisical', 'aws', 'doppler', 'azure', 'scaleway', 'phase')",
            )
            .await?;

        // ── dns_provider (upstream 0185) ─────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(DnsProvider::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("dnsProviderId")).text().not_null().primary_key(),
                    )
                    .col(ColumnDef::new(DnsProvider::Name).text().not_null())
                    .col(
                        ColumnDef::new(DnsProvider::ProviderType)
                            .custom(Alias::new("dns_provider_type"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(DnsProvider::Config).json_binary().not_null())
                    .col(ColumnDef::new(DnsProvider::OrganizationId).text().not_null())
                    .col(ColumnDef::new(DnsProvider::CreatedAt).text().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(DnsProvider::Table, DnsProvider::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("dns_provider_org_name_idx")
                    .table(DnsProvider::Table)
                    .col(DnsProvider::OrganizationId)
                    .col(DnsProvider::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // ── vault_provider (upstream 0181) ───────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(VaultProvider::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("vaultProviderId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(VaultProvider::Name).text().not_null())
                    .col(
                        ColumnDef::new(VaultProvider::ProviderType)
                            .custom(Alias::new("vault_provider_type"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(VaultProvider::Config).json_binary().not_null())
                    .col(
                        ColumnDef::new(VaultProvider::Assignments)
                            .json_binary()
                            .not_null()
                            .default("[]"),
                    )
                    .col(ColumnDef::new(VaultProvider::OrganizationId).text().not_null())
                    .col(ColumnDef::new(VaultProvider::CreatedAt).text().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(VaultProvider::Table, VaultProvider::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("vault_provider_org_name_idx")
                    .table(VaultProvider::Table)
                    .col(VaultProvider::OrganizationId)
                    .col(VaultProvider::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order.
        manager.drop_table(Table::drop().table(VaultProvider::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(DnsProvider::Table).to_owned()).await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS \"vault_provider_type\"")
            .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS \"dns_provider_type\"")
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────
// Column names are upstream-verbatim camelCase (multi-word names only).

#[derive(DeriveIden)]
enum DnsProvider {
    Table,
    Name,
    #[sea_orm(iden = "provider_type")]
    ProviderType,
    Config,
    #[sea_orm(iden = "organizationId")]
    OrganizationId,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
}

#[derive(DeriveIden)]
enum VaultProvider {
    Table,
    Name,
    #[sea_orm(iden = "provider_type")]
    ProviderType,
    Config,
    Assignments,
    #[sea_orm(iden = "organizationId")]
    OrganizationId,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
}

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}
