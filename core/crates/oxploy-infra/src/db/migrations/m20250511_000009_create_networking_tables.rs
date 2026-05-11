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
                        ColumnDef::new(Certificate::CertificateId)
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
                        ColumnDef::new(Certificate::OrganizationId)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Certificate::ServerId).text())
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
                        ColumnDef::new(Port::PortId)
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
                        ColumnDef::new(Port::ApplicationId)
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
                        ColumnDef::new(Redirect::RedirectId)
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
                        ColumnDef::new(Redirect::ApplicationId)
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
                        ColumnDef::new(Security::SecurityId)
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
                        ColumnDef::new(Security::ApplicationId)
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
                    .col(Security::ApplicationId)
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
    CertificateId,
    Name,
    CertificateData,
    PrivateKey,
    CertificatePath,
    AutoRenew,
    OrganizationId,
    ServerId,
}

#[derive(DeriveIden)]
enum Port {
    Table,
    PortId,
    PublishedPort,
    PublishMode,
    TargetPort,
    Protocol,
    ApplicationId,
}

#[derive(DeriveIden)]
enum Redirect {
    Table,
    RedirectId,
    Regex,
    Replacement,
    Permanent,
    UniqueConfigKey,
    CreatedAt,
    ApplicationId,
}

#[derive(DeriveIden)]
enum Security {
    Table,
    SecurityId,
    Username,
    Password,
    CreatedAt,
    ApplicationId,
}
