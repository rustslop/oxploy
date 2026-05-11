//! Create auth-related tables: user, account, verification, two_factor, session, apikey, sso_provider.
//!
//! Maps to: dokploy/packages/server/src/db/schema/account.ts (account, verification, twoFactor, apikey tables),
//!          dokploy/packages/server/src/db/schema/user.ts (user table),
//!          dokploy/packages/server/src/db/schema/session.ts (session table),
//!          dokploy/packages/server/src/db/schema/sso.ts (sso_provider table).

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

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
                    .col(text(User::FirstName).not_null().default(""))
                    .col(text(User::LastName).not_null().default(""))
                    .col(boolean(User::IsRegistered).not_null().default(false))
                    .col(
                        text(User::ExpirationDate)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(text(User::CreatedAtText).not_null())
                    .col(
                        timestamp(User::CreatedAtTs)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(boolean(User::TwoFactorEnabled))
                    .col(text(User::Email).not_null().unique_key())
                    .col(boolean(User::EmailVerified).not_null())
                    .col(text(User::Image))
                    .col(boolean(User::Banned))
                    .col(text(User::BanReason))
                    .col(timestamp(User::BanExpires))
                    .col(timestamp(User::UpdatedAt).not_null())
                    .col(text(User::Role).not_null().default("user"))
                    .col(boolean(User::EnablePaidFeatures).not_null().default(false))
                    .col(
                        boolean(User::AllowImpersonation)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(User::EnableEnterpriseFeatures)
                            .not_null()
                            .default(false),
                    )
                    .col(text(User::LicenseKey))
                    .col(
                        boolean(User::IsValidEnterpriseLicense)
                            .not_null()
                            .default(false),
                    )
                    .col(text(User::StripeCustomerId))
                    .col(text(User::StripeSubscriptionId))
                    .col(
                        integer(User::ServersQuantity).not_null().default(0),
                    )
                    .col(
                        boolean(User::SendInvoiceNotifications)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(User::IsEnterpriseCloud)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Alias::new("trustedOrigins"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .col(
                        ColumnDef::new(Alias::new("bookmarkedTemplates"))
                            .array(ColumnType::String(StringLen::None)),
                    )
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
                    .col(text(Account::AccessToken))
                    .col(text(Account::RefreshToken))
                    .col(text(Account::IdToken))
                    .col(timestamp(Account::AccessTokenExpiresAt))
                    .col(timestamp(Account::RefreshTokenExpiresAt))
                    .col(text(Account::Scope))
                    .col(text(Account::Password))
                    .col(
                        boolean(Account::Is2FAEnabled)
                            .not_null()
                            .default(false),
                    )
                    .col(timestamp(Account::CreatedAt).not_null())
                    .col(timestamp(Account::UpdatedAt).not_null())
                    .col(text(Account::ResetPasswordToken))
                    .col(text(Account::ResetPasswordExpiresAt))
                    .col(text(Account::ConfirmationToken))
                    .col(text(Account::ConfirmationExpiresAt))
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
                    .col(timestamp(Verification::CreatedAt))
                    .col(timestamp(Verification::UpdatedAt))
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
                    .col(text(Session::IpAddress))
                    .col(text(Session::UserAgent))
                    .col(text(Session::UserId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Session::Table, Session::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(Session::ImpersonatedBy))
                    .col(text(Session::ActiveOrganizationId))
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
                    .col(text(Apikey::Name))
                    .col(text(Apikey::Start))
                    .col(text(Apikey::Prefix))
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
                    .col(integer(Apikey::RefillInterval))
                    .col(integer(Apikey::RefillAmount))
                    .col(timestamp(Apikey::LastRefillAt))
                    .col(boolean(Apikey::Enabled))
                    .col(boolean(Apikey::RateLimitEnabled))
                    .col(integer(Apikey::RateLimitTimeWindow))
                    .col(integer(Apikey::RateLimitMax))
                    .col(integer(Apikey::RequestCount))
                    .col(integer(Apikey::Remaining))
                    .col(timestamp(Apikey::LastRequest))
                    .col(timestamp(Apikey::ExpiresAt))
                    .col(timestamp(Apikey::CreatedAt).not_null())
                    .col(timestamp(Apikey::UpdatedAt).not_null())
                    .col(text(Apikey::Permissions))
                    .col(text(Apikey::Metadata))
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
                    .col(text(SsoProvider::OidcConfig))
                    .col(text(SsoProvider::SamlConfig))
                    .col(text(SsoProvider::ProviderId).unique_key())
                    .col(text(SsoProvider::UserId))
                    .foreign_key(
                        ForeignKey::create()
                            .from(SsoProvider::Table, SsoProvider::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(SsoProvider::OrganizationId))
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
