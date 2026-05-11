//! Maps to: dokploy/drizzle/schema.ts — slack, telegram, discord, email, resend,
//! gotify, ntfy, mattermost, custom, lark, pushover, teams, notification
//!
//! Creates all notification provider tables and the unified notification
//! configuration table.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── slack ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Slack::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Slack::SlackId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Slack::WebhookUrl)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Slack::Channel).text())
                    .to_owned(),
            )
            .await?;

        // ── telegram ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Telegram::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Telegram::TelegramId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Telegram::BotToken)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Telegram::ChatId).text().not_null())
                    .col(ColumnDef::new(Telegram::MessageThreadId).text())
                    .to_owned(),
            )
            .await?;

        // ── discord ──────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Discord::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Discord::DiscordId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Discord::WebhookUrl)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Discord::Decoration).boolean())
                    .to_owned(),
            )
            .await?;

        // ── email ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Email::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Email::EmailId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Email::SmtpServer)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Email::SmtpPort).integer().not_null())
                    .col(ColumnDef::new(Email::Username).text().not_null())
                    .col(ColumnDef::new(Email::Password).text().not_null())
                    .col(ColumnDef::new(Email::FromAddress).text().not_null())
                    .col(
                        ColumnDef::new(Email::ToAddresses)
                            .array(ColumnType::Text)
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── resend ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Resend::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Resend::ResendId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Resend::ApiKey).text().not_null())
                    .col(ColumnDef::new(Resend::FromAddress).text().not_null())
                    .col(
                        ColumnDef::new(Resend::ToAddresses)
                            .array(ColumnType::Text)
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── gotify ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Gotify::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Gotify::GotifyId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Gotify::ServerUrl)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Gotify::AppToken).text().not_null())
                    .col(
                        ColumnDef::new(Gotify::Priority)
                            .integer()
                            .not_null()
                            .default(5),
                    )
                    .col(ColumnDef::new(Gotify::Decoration).boolean())
                    .to_owned(),
            )
            .await?;

        // ── ntfy ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Ntfy::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Ntfy::NtfyId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Ntfy::ServerUrl).text().not_null())
                    .col(ColumnDef::new(Ntfy::Topic).text().not_null())
                    .col(ColumnDef::new(Ntfy::AccessToken).text())
                    .col(
                        ColumnDef::new(Ntfy::Priority)
                            .integer()
                            .not_null()
                            .default(3),
                    )
                    .to_owned(),
            )
            .await?;

        // ── mattermost ───────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Mattermost::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Mattermost::MattermostId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Mattermost::WebhookUrl)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Mattermost::Channel).text())
                    .col(ColumnDef::new(Mattermost::Username).text())
                    .to_owned(),
            )
            .await?;

        // ── custom ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Custom::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Custom::CustomId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Custom::Endpoint).text().not_null())
                    .col(
                        ColumnDef::new(Custom::Headers)
                            .json_binary(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── lark ─────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Lark::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Lark::LarkId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Lark::WebhookUrl)
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── pushover ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Pushover::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Pushover::PushoverId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Pushover::UserKey).text().not_null())
                    .col(ColumnDef::new(Pushover::ApiToken).text().not_null())
                    .col(
                        ColumnDef::new(Pushover::Priority)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(Pushover::Retry).integer())
                    .col(ColumnDef::new(Pushover::Expire).integer())
                    .to_owned(),
            )
            .await?;

        // ── teams ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Teams::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Teams::TeamsId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Teams::WebhookUrl)
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── notification ─────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Notification::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Notification::NotificationId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Notification::Name).text().not_null())
                    .col(
                        ColumnDef::new(Notification::AppDeploy)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::AppBuildError)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::DatabaseBackup)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::VolumeBackup)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::DokployRestart)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::DokployBackup)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::DockerCleanup)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::ServerThreshold)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Notification::NotificationType)
                            .custom(Alias::new("notification_type"))
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Notification::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Notification::SlackId).text())
                    .col(ColumnDef::new(Notification::TelegramId).text())
                    .col(ColumnDef::new(Notification::DiscordId).text())
                    .col(ColumnDef::new(Notification::EmailId).text())
                    .col(ColumnDef::new(Notification::ResendId).text())
                    .col(ColumnDef::new(Notification::GotifyId).text())
                    .col(ColumnDef::new(Notification::NtfyId).text())
                    .col(ColumnDef::new(Notification::MattermostId).text())
                    .col(ColumnDef::new(Notification::CustomId).text())
                    .col(ColumnDef::new(Notification::LarkId).text())
                    .col(ColumnDef::new(Notification::PushoverId).text())
                    .col(ColumnDef::new(Notification::TeamsId).text())
                    .col(
                        ColumnDef::new(Notification::OrganizationId)
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Notification::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Teams::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Pushover::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Lark::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Custom::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Mattermost::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Ntfy::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Gotify::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Resend::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Email::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Discord::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Telegram::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Slack::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────

#[derive(DeriveIden)]
enum Slack {
    Table,
    SlackId,
    WebhookUrl,
    Channel,
}

#[derive(DeriveIden)]
enum Telegram {
    Table,
    TelegramId,
    BotToken,
    ChatId,
    MessageThreadId,
}

#[derive(DeriveIden)]
enum Discord {
    Table,
    DiscordId,
    WebhookUrl,
    Decoration,
}

#[derive(DeriveIden)]
enum Email {
    Table,
    EmailId,
    SmtpServer,
    SmtpPort,
    Username,
    Password,
    FromAddress,
    ToAddresses,
}

#[derive(DeriveIden)]
enum Resend {
    Table,
    ResendId,
    ApiKey,
    FromAddress,
    ToAddresses,
}

#[derive(DeriveIden)]
enum Gotify {
    Table,
    GotifyId,
    ServerUrl,
    AppToken,
    Priority,
    Decoration,
}

#[derive(DeriveIden)]
enum Ntfy {
    Table,
    NtfyId,
    ServerUrl,
    Topic,
    AccessToken,
    Priority,
}

#[derive(DeriveIden)]
enum Mattermost {
    Table,
    MattermostId,
    WebhookUrl,
    Channel,
    Username,
}

#[derive(DeriveIden)]
enum Custom {
    Table,
    CustomId,
    Endpoint,
    Headers,
}

#[derive(DeriveIden)]
enum Lark {
    Table,
    LarkId,
    WebhookUrl,
}

#[derive(DeriveIden)]
enum Pushover {
    Table,
    PushoverId,
    UserKey,
    ApiToken,
    Priority,
    Retry,
    Expire,
}

#[derive(DeriveIden)]
enum Teams {
    Table,
    TeamsId,
    WebhookUrl,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    NotificationId,
    Name,
    AppDeploy,
    AppBuildError,
    DatabaseBackup,
    VolumeBackup,
    DokployRestart,
    DokployBackup,
    DockerCleanup,
    ServerThreshold,
    NotificationType,
    CreatedAt,
    SlackId,
    TelegramId,
    DiscordId,
    EmailId,
    ResendId,
    GotifyId,
    NtfyId,
    MattermostId,
    CustomId,
    LarkId,
    PushoverId,
    TeamsId,
    OrganizationId,
}
