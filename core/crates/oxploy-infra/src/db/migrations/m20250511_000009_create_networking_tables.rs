//! Maps to: dokploy/drizzle/schema.ts — certificate, port, redirect, security
//!
//! Creates networking-related tables for TLS certificates, port mappings,
//! HTTP redirects, and basic-auth security entries.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── certificate ──────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Certificate::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("certificateId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Certificate::Name).text().not_null())
                    .col(
                        ColumnDef::new(Certificate::CertificateData)
                            .text()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Certificate::PrivateKey)
                            .text()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Certificate::CertificatePath)
                            .text()
                            .not_null()
                            .unique_key(),
                    )
                    .col(ColumnDef::new(Certificate::AutoRenew).boolean())
                    .col(
                        ColumnDef::new(Alias::new("organizationId"))
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("serverId")).text())
                    .to_owned(),
            )
            .await?;

        // ── port ─────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Port::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("portId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Port::PublishedPort)
                            .integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Port::PublishMode)
                            .custom(Alias::new("publish_mode_type"))
                            .not_null()
                            .default("host"),
                    )
                    .col(
                        ColumnDef::new(Port::TargetPort)
                            .integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Port::Protocol)
                            .custom(Alias::new("protocol_type"))
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("applicationId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── redirect ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Redirect::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("redirectId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Redirect::Regex).text().not_null())
                    .col(
                        ColumnDef::new(Redirect::Replacement)
                            .text()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Redirect::Permanent)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(Redirect::UniqueConfigKey).integer().auto_increment())
                    .col(
                        ColumnDef::new(Redirect::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Alias::new("applicationId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── security ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Security::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("securityId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Security::Username).text().not_null())
                    .col(ColumnDef::new(Security::Password).text().not_null())
                    .col(
                        ColumnDef::new(Security::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Alias::new("applicationId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // Unique constraint: (username, applicationId)
        manager
            .create_index(
                Index::create()
                    .name("security_username_applicationId_key")
                    .table(Security::Table)
                    .col(Security::Username)
                    .col(Alias::new("applicationId"))
                    .unique()
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("security_username_applicationId_key")
                    .table(Security::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Security::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Redirect::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Port::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Certificate::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────

#[derive(DeriveIden)]
enum Certificate {
    Table,
    Name,
    CertificateData,
    PrivateKey,
    CertificatePath,
    AutoRenew,
}

#[derive(DeriveIden)]
enum Port {
    Table,
    PublishedPort,
    PublishMode,
    TargetPort,
    Protocol,
}

#[derive(DeriveIden)]
enum Redirect {
    Table,
    Regex,
    Replacement,
    Permanent,
    UniqueConfigKey,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Security {
    Table,
    Username,
    Password,
    CreatedAt,
}
