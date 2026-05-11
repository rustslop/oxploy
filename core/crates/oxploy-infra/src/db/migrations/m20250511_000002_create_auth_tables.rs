//! Create auth-related tables: user, account, verification, two_factor, session, apikey, sso_provider.
//!
//! Maps to: dokploy/packages/server/src/db/schema/account.ts (account, verification, twoFactor, apikey tables),
//!          dokploy/packages/server/src/db/schema/user.ts (user table),
//!          dokploy/packages/server/src/db/schema/session.ts (session table),
//!          dokploy/packages/server/src/db/schema/sso.ts (sso_provider table).

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports, dead_code)]

use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── user ──────────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(User::Table)
                    .if_not_exists()
                    .col(text(User::Id).primary_key())
                    .col(text(Alias::new("firstName")).not_null().default(""))
                    .col(text(Alias::new("lastName")).not_null().default(""))
                    .col(
                        boolean(Alias::new("isRegistered")).not_null().default(false),
                    )
                    .col(
                        text(Alias::new("expirationDate"))
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(text(Alias::new("createdAt")).not_null())
                    .col(
                        timestamp(Alias::new("created_at"))
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Alias::new("two_factor_enabled")).boolean())
                    .col(text(User::Email).not_null().unique_key())
                    .col(boolean(Alias::new("email_verified")).not_null())
                    .col(ColumnDef::new(User::Image).text())
                    .col(ColumnDef::new(User::Banned).boolean())
                    .col(ColumnDef::new(Alias::new("ban_reason")).text())
                    .col(ColumnDef::new(Alias::new("ban_expires")).timestamp())
                    .col(timestamp(Alias::new("updated_at")).not_null())
                    .col(text(User::Role).not_null().default("user"))
                    .col(
                        boolean(Alias::new("enablePaidFeatures")).not_null().default(false),
                    )
                    .col(
                        boolean(Alias::new("allowImpersonation"))
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Alias::new("enableEnterpriseFeatures"))
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(Alias::new("licenseKey")).text())
                    .col(
                        boolean(Alias::new("isValidEnterpriseLicense"))
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(Alias::new("stripeCustomerId")).text())
                    .col(ColumnDef::new(Alias::new("stripeSubscriptionId")).text())
                    .col(
                        integer(Alias::new("serversQuantity")).not_null().default(0),
                    )
                    .col(
                        boolean(Alias::new("sendInvoiceNotifications"))
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Alias::new("isEnterpriseCloud"))
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(Alias::new("trustedOrigins")).json())
                    .col(ColumnDef::new(Alias::new("bookmarkedTemplates")).json())
                    .to_owned(),
            )
            .await?;

        // ── account ───────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Account::Table)
                    .if_not_exists()
                    .col(text(Account::Id).primary_key())
                    .col(text(Account::AccountId).not_null())
                    .col(text(Account::ProviderId).not_null())
                    .col(text(Account::UserId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Account::Table, Account::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(ColumnDef::new(Account::AccessToken).text())
                    .col(ColumnDef::new(Account::RefreshToken).text())
                    .col(ColumnDef::new(Account::IdToken).text())
                    .col(ColumnDef::new(Account::AccessTokenExpiresAt).timestamp())
                    .col(ColumnDef::new(Account::RefreshTokenExpiresAt).timestamp())
                    .col(ColumnDef::new(Account::Scope).text())
                    .col(ColumnDef::new(Account::Password).text())
                    .col(
                        boolean(Alias::new("is2FAEnabled"))
                            .not_null()
                            .default(false),
                    )
                    .col(timestamp(Account::CreatedAt).not_null())
                    .col(timestamp(Account::UpdatedAt).not_null())
                    .col(ColumnDef::new(Alias::new("resetPasswordToken")).text())
                    .col(ColumnDef::new(Alias::new("resetPasswordExpiresAt")).text())
                    .col(ColumnDef::new(Alias::new("confirmationToken")).text())
                    .col(ColumnDef::new(Alias::new("confirmationExpiresAt")).text())
                    .to_owned(),
            )
            .await?;

        // ── verification ──────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Verification::Table)
                    .if_not_exists()
                    .col(text(Verification::Id).primary_key())
                    .col(text(Verification::Identifier).not_null())
                    .col(text(Verification::Value).not_null())
                    .col(timestamp(Verification::ExpiresAt).not_null())
                    .col(ColumnDef::new(Verification::CreatedAt).timestamp())
                    .col(ColumnDef::new(Verification::UpdatedAt).timestamp())
                    .to_owned(),
            )
            .await?;

        // ── two_factor ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(TwoFactor::Table)
                    .if_not_exists()
                    .col(text(TwoFactor::Id).primary_key())
                    .col(text(TwoFactor::Secret).not_null())
                    .col(text(TwoFactor::BackupCodes).not_null())
                    .col(text(TwoFactor::UserId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(TwoFactor::Table, TwoFactor::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        // ── session ───────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Session::Table)
                    .if_not_exists()
                    .col(text(Session::Id).primary_key())
                    .col(timestamp(Session::ExpiresAt).not_null())
                    .col(text(Session::Token).not_null().unique_key())
                    .col(timestamp(Session::CreatedAt).not_null())
                    .col(timestamp(Session::UpdatedAt).not_null())
                    .col(ColumnDef::new(Session::IpAddress).text())
                    .col(ColumnDef::new(Session::UserAgent).text())
                    .col(text(Session::UserId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Session::Table, Session::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(ColumnDef::new(Session::ImpersonatedBy).text())
                    .col(ColumnDef::new(Session::ActiveOrganizationId).text())
                    .to_owned(),
            )
            .await?;

        // ── apikey ────────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Apikey::Table)
                    .if_not_exists()
                    .col(text(Apikey::Id).primary_key())
                    .col(ColumnDef::new(Apikey::Name).text())
                    .col(ColumnDef::new(Apikey::Start).text())
                    .col(ColumnDef::new(Apikey::Prefix).text())
                    .col(text(Apikey::Key).not_null())
                    .col(
                        text(Apikey::ConfigId)
                            .not_null()
                            .default("default"),
                    )
                    .col(text(Apikey::ReferenceId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Apikey::Table, Apikey::ReferenceId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(ColumnDef::new(Apikey::RefillInterval).integer())
                    .col(ColumnDef::new(Apikey::RefillAmount).integer())
                    .col(ColumnDef::new(Apikey::LastRefillAt).timestamp())
                    .col(ColumnDef::new(Apikey::Enabled).boolean())
                    .col(ColumnDef::new(Apikey::RateLimitEnabled).boolean())
                    .col(ColumnDef::new(Apikey::RateLimitTimeWindow).integer())
                    .col(ColumnDef::new(Apikey::RateLimitMax).integer())
                    .col(ColumnDef::new(Apikey::RequestCount).integer())
                    .col(ColumnDef::new(Apikey::Remaining).integer())
                    .col(ColumnDef::new(Apikey::LastRequest).timestamp())
                    .col(ColumnDef::new(Apikey::ExpiresAt).timestamp())
                    .col(timestamp(Apikey::CreatedAt).not_null())
                    .col(timestamp(Apikey::UpdatedAt).not_null())
                    .col(ColumnDef::new(Apikey::Permissions).text())
                    .col(ColumnDef::new(Apikey::Metadata).text())
                    .to_owned(),
            )
            .await?;

        // ── sso_provider ──────────────────────────────────────────────────
        // Note: organization_id is NOT a FK here because the organization
        // table is created in the next migration. The FK will be added later.
        manager
            .create_table(
                Table::create()
                    .table(SsoProvider::Table)
                    .if_not_exists()
                    .col(text(SsoProvider::Id).primary_key())
                    .col(text(SsoProvider::Issuer).not_null())
                    .col(ColumnDef::new(SsoProvider::OidcConfig).text())
                    .col(ColumnDef::new(SsoProvider::SamlConfig).text())
                    .col(text(SsoProvider::ProviderId).unique_key())
                    .col(ColumnDef::new(SsoProvider::UserId).text())
                    .foreign_key(
                        ForeignKey::create()
                            .from(SsoProvider::Table, SsoProvider::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(ColumnDef::new(SsoProvider::OrganizationId).text())
                    .col(text(SsoProvider::Domain).not_null())
                    .col(
                        timestamp(SsoProvider::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order to respect FK constraints.
        manager
            .drop_table(Table::drop().table(SsoProvider::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Apikey::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Session::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(TwoFactor::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Verification::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Account::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(User::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Helper modules for table/column identifiers ──────────────────────────

#[derive(DeriveIden)]
enum User {
    Table,
    Id,
    FirstName,
    LastName,
    IsRegistered,
    ExpirationDate,
    CreatedAtText,
    CreatedAtTs,
    TwoFactorEnabled,
    Email,
    EmailVerified,
    Image,
    Banned,
    BanReason,
    BanExpires,
    UpdatedAt,
    Role,
    EnablePaidFeatures,
    AllowImpersonation,
    EnableEnterpriseFeatures,
    LicenseKey,
    IsValidEnterpriseLicense,
    StripeCustomerId,
    StripeSubscriptionId,
    ServersQuantity,
    SendInvoiceNotifications,
    IsEnterpriseCloud,
}

#[derive(DeriveIden)]
enum Account {
    Table,
    Id,
    AccountId,
    ProviderId,
    UserId,
    AccessToken,
    RefreshToken,
    IdToken,
    AccessTokenExpiresAt,
    RefreshTokenExpiresAt,
    Scope,
    Password,
    Is2FAEnabled,
    CreatedAt,
    UpdatedAt,
    ResetPasswordToken,
    ResetPasswordExpiresAt,
    ConfirmationToken,
    ConfirmationExpiresAt,
}

#[derive(DeriveIden)]
enum Verification {
    Table,
    Id,
    Identifier,
    Value,
    ExpiresAt,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum TwoFactor {
    Table,
    Id,
    Secret,
    BackupCodes,
    UserId,
}

#[derive(DeriveIden)]
enum Session {
    Table,
    Id,
    ExpiresAt,
    Token,
    CreatedAt,
    UpdatedAt,
    IpAddress,
    UserAgent,
    UserId,
    ImpersonatedBy,
    ActiveOrganizationId,
}

#[derive(DeriveIden)]
enum Apikey {
    Table,
    Id,
    Name,
    Start,
    Prefix,
    Key,
    ConfigId,
    ReferenceId,
    RefillInterval,
    RefillAmount,
    LastRefillAt,
    Enabled,
    RateLimitEnabled,
    RateLimitTimeWindow,
    RateLimitMax,
    RequestCount,
    Remaining,
    LastRequest,
    ExpiresAt,
    CreatedAt,
    UpdatedAt,
    Permissions,
    Metadata,
}

#[derive(DeriveIden)]
enum SsoProvider {
    Table,
    Id,
    Issuer,
    OidcConfig,
    SamlConfig,
    ProviderId,
    UserId,
    OrganizationId,
    Domain,
    CreatedAt,
}
