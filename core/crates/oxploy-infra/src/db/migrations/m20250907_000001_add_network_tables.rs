//! Maps to: dokploy/packages/server/src/db/schema/network.ts
//!
//! Mirrors upstream drizzle migrations 0175_fantastic_peter_quill,
//! 0178_silky_randall, and 0186_tearful_dragon_man (batch A of the
//! schema-parity plan): the `network_driver` enum, the managed-Docker-network
//! `network` table, and network-attach columns on application, compose, and
//! the six database-engine tables.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Tables receiving `networkIds` / `detachDokployNetwork` columns.
const NETWORK_ID_TABLES: &[&str] =
    &["application", "libsql", "mariadb", "mongo", "mysql", "postgres", "redis"];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── network_driver enum ──────────────────────────────────────
        manager
            .get_connection()
            .execute_unprepared("CREATE TYPE \"network_driver\" AS ENUM ('bridge', 'overlay')")
            .await?;

        // ── network ──────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Network::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Alias::new("networkId")).text().not_null().primary_key())
                    .col(ColumnDef::new(Network::Name).text().not_null())
                    .col(ColumnDef::new(Network::DockerId).text())
                    .col(
                        ColumnDef::new(Network::Driver)
                            .custom(Alias::new("network_driver"))
                            .not_null()
                            .default("bridge"),
                    )
                    .col(ColumnDef::new(Network::Internal).boolean().not_null().default(false))
                    .col(ColumnDef::new(Network::Attachable).boolean().not_null().default(false))
                    .col(ColumnDef::new(Network::EnableIpv4).boolean().not_null().default(true))
                    .col(ColumnDef::new(Network::EnableIpv6).boolean().not_null().default(false))
                    .col(ColumnDef::new(Network::Mtu).integer())
                    .col(ColumnDef::new(Network::Ipam).json_binary().default("{}"))
                    .col(ColumnDef::new(Network::CreatedAt).text().not_null())
                    .col(ColumnDef::new(Network::OrganizationId).text().not_null())
                    .col(ColumnDef::new(Network::ServerId).text())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Network::Table, Network::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Network::Table, Network::ServerId)
                            .to(Server::Table, Alias::new("serverId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        // ── networkIds / detachDokployNetwork on services ────────────
        // Upstream types `networkIds` as `text[]`; oxploy stores it as jsonb
        // (same mapping as application.watch_paths) so the SQLite test
        // harness, which cannot bind PG array columns, keeps working.
        for table in NETWORK_ID_TABLES {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .add_column(
                            ColumnDef::new(Alias::new("networkIds")).json_binary().default("[]"),
                        )
                        .add_column(
                            ColumnDef::new(Alias::new("detachDokployNetwork"))
                                .boolean()
                                .not_null()
                                .default(false),
                        )
                        .to_owned(),
                )
                .await?;
        }

        // ── serviceNetworks on compose ───────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("compose"))
                    .add_column(
                        ColumnDef::new(Alias::new("serviceNetworks")).json_binary().default("[]"),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order.
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("compose"))
                    .drop_column(Alias::new("serviceNetworks"))
                    .to_owned(),
            )
            .await?;

        for table in NETWORK_ID_TABLES.iter().rev() {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .drop_column(Alias::new("networkIds"))
                        .drop_column(Alias::new("detachDokployNetwork"))
                        .to_owned(),
                )
                .await?;
        }

        manager.drop_table(Table::drop().table(Network::Table).to_owned()).await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS \"network_driver\"")
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────
// Column names are upstream-verbatim camelCase (multi-word names only);
// single-word variants need no override.

#[derive(DeriveIden)]
enum Network {
    Table,
    Name,
    #[sea_orm(iden = "dockerId")]
    DockerId,
    Driver,
    Internal,
    Attachable,
    #[sea_orm(iden = "enableIPv4")]
    EnableIpv4,
    #[sea_orm(iden = "enableIPv6")]
    EnableIpv6,
    Mtu,
    Ipam,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "organizationId")]
    OrganizationId,
    #[sea_orm(iden = "serverId")]
    ServerId,
}

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}

/// Reference to the `server` table (created in m20250511_000006).
#[derive(DeriveIden)]
enum Server {
    Table,
}
