//! Maps to: dokploy/packages/server/src/db/schema/forward-auth.ts,
//!          dokploy/packages/server/src/db/schema/scim.ts,
//!          dokploy/packages/server/src/db/schema/passkey.ts (upstream 0177)
//!
//! Mirrors upstream drizzle migrations 0170_amusing_spot (forward_auth_settings
//! table; its domain.forwardAuthEnabled column lands in batch C with the other
//! drift columns), 0173_aspiring_annihilus (scim_provider), and
//! 0177_glossy_brother_voodoo (passkey) as one migration (batch D of the
//! schema-parity plan). These back cloud-gated features; feature code stays
//! behind `cfg(feature = "cloud")` per master-plan convention.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── forward_auth_settings (upstream 0170) ────────────────────
        manager
            .create_table(
                Table::create()
                    .table(ForwardAuthSettings::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("forwardAuthSettingsId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ForwardAuthSettings::AuthDomain).text().not_null())
                    .col(ColumnDef::new(ForwardAuthSettings::BaseDomain).text().not_null())
                    .col(
                        ColumnDef::new(ForwardAuthSettings::Https)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(ForwardAuthSettings::CertificateType)
                            .custom(Alias::new("certificate_type"))
                            .not_null()
                            .default("letsencrypt"),
                    )
                    .col(ColumnDef::new(ForwardAuthSettings::CustomCertResolver).text())
                    .col(ColumnDef::new(ForwardAuthSettings::ProviderId).text())
                    .col(ColumnDef::new(ForwardAuthSettings::ServerId).text().unique_key())
                    .col(ColumnDef::new(ForwardAuthSettings::CreatedAt).text().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(ForwardAuthSettings::Table, ForwardAuthSettings::ProviderId)
                            .to(SsoProvider::Table, SsoProvider::ProviderId)
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(ForwardAuthSettings::Table, ForwardAuthSettings::ServerId)
                            .to(Server::Table, Alias::new("serverId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        // ── scim_provider (upstream 0173; upstream uses snake_case here) ──
        manager
            .create_table(
                Table::create()
                    .table(ScimProvider::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(ScimProvider::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(ScimProvider::ProviderId).text().not_null().unique_key())
                    .col(ColumnDef::new(ScimProvider::ScimToken).text().not_null().unique_key())
                    .col(ColumnDef::new(ScimProvider::OrganizationId).text())
                    .foreign_key(
                        ForeignKey::create()
                            .from(ScimProvider::Table, ScimProvider::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        // ── passkey (upstream 0177; upstream uses snake_case here) ───
        manager
            .create_table(
                Table::create()
                    .table(Passkey::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Passkey::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(Passkey::Name).text())
                    .col(ColumnDef::new(Passkey::PublicKey).text().not_null())
                    .col(ColumnDef::new(Passkey::UserId).text().not_null())
                    .col(ColumnDef::new(Passkey::CredentialId).text().not_null())
                    .col(ColumnDef::new(Passkey::Counter).integer().not_null())
                    .col(ColumnDef::new(Passkey::DeviceType).text().not_null())
                    .col(ColumnDef::new(Passkey::BackedUp).boolean().not_null())
                    .col(ColumnDef::new(Passkey::Transports).text())
                    .col(ColumnDef::new(Passkey::CreatedAt).timestamp())
                    .col(ColumnDef::new(Passkey::Aaguid).text())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Passkey::Table, Passkey::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("passkey_userId_idx")
                    .table(Passkey::Table)
                    .col(Passkey::UserId)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("passkey_credentialID_idx")
                    .table(Passkey::Table)
                    .col(Passkey::CredentialId)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order.
        manager
            .drop_index(
                Index::drop().name("passkey_credentialID_idx").table(Passkey::Table).to_owned(),
            )
            .await?;
        manager
            .drop_index(Index::drop().name("passkey_userId_idx").table(Passkey::Table).to_owned())
            .await?;
        manager.drop_table(Table::drop().table(Passkey::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ScimProvider::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ForwardAuthSettings::Table).to_owned()).await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────
// forward_auth_settings uses upstream camelCase columns; scim_provider and
// passkey use upstream snake_case columns (better-auth convention upstream).

#[derive(DeriveIden)]
enum ForwardAuthSettings {
    Table,
    #[sea_orm(iden = "authDomain")]
    AuthDomain,
    #[sea_orm(iden = "baseDomain")]
    BaseDomain,
    Https,
    #[sea_orm(iden = "certificate_type")]
    CertificateType,
    #[sea_orm(iden = "customCertResolver")]
    CustomCertResolver,
    #[sea_orm(iden = "providerId")]
    ProviderId,
    #[sea_orm(iden = "serverId")]
    ServerId,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
}

#[derive(DeriveIden)]
enum ScimProvider {
    Table,
    Id,
    #[sea_orm(iden = "provider_id")]
    ProviderId,
    #[sea_orm(iden = "scim_token")]
    ScimToken,
    #[sea_orm(iden = "organization_id")]
    OrganizationId,
}

#[derive(DeriveIden)]
enum Passkey {
    Table,
    Id,
    Name,
    #[sea_orm(iden = "public_key")]
    PublicKey,
    #[sea_orm(iden = "user_id")]
    UserId,
    #[sea_orm(iden = "credential_id")]
    CredentialId,
    Counter,
    #[sea_orm(iden = "device_type")]
    DeviceType,
    #[sea_orm(iden = "backed_up")]
    BackedUp,
    Transports,
    #[sea_orm(iden = "created_at")]
    CreatedAt,
    Aaguid,
}

/// Reference to the `sso_provider` table (created in m20250511_000002).
#[derive(DeriveIden)]
enum SsoProvider {
    Table,
    #[sea_orm(iden = "provider_id")]
    ProviderId,
}

/// Reference to the `server` table (created in m20250511_000006).
#[derive(DeriveIden)]
enum Server {
    Table,
}

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}

/// Reference to the `user` table (created in m20250511_000002).
#[derive(DeriveIden)]
enum User {
    Table,
    Id,
}
