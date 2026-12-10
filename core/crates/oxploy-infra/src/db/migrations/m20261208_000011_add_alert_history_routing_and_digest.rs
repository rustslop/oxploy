//! Alert history, event routing rules, weekly digest settings, and new event
//! catalog flags (P13.S04; NTF-028, NTF-029, NTF-030, NTF-031).
//!
//! 1. Adds `swarm_unhealthy`, `version_mismatch`, and `weekly_digest` boolean
//!    flags on `notification` (all off by default).
//! 2. Creates `alert_history` to store every alert with its state (`open`,
//!    `resolved`, `closed`), resolution, delivery counts, and occurrence count.
//! 3. Creates `notification_route` and `notification_route_channel` for routing
//!    events and severities to notification channels.
//! 4. Creates `notification_digest_settings` for the weekly digest schedule and
//!    last delivery watermark.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::SwarmUnhealthy)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::VersionMismatch)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::WeeklyDigest)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(AlertHistory::Table)
                    .col(ColumnDef::new(AlertHistory::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(AlertHistory::Event).text().not_null())
                    .col(ColumnDef::new(AlertHistory::ResourceType).text())
                    .col(ColumnDef::new(AlertHistory::ResourceId).text())
                    .col(ColumnDef::new(AlertHistory::Severity).text().not_null().default("info"))
                    .col(ColumnDef::new(AlertHistory::Title).text().not_null())
                    .col(ColumnDef::new(AlertHistory::Body).text().not_null())
                    .col(ColumnDef::new(AlertHistory::Fields).json_binary())
                    .col(ColumnDef::new(AlertHistory::State).text().not_null().default("open"))
                    .col(ColumnDef::new(AlertHistory::Resolution).text())
                    .col(ColumnDef::new(AlertHistory::ResolutionNote).text())
                    .col(ColumnDef::new(AlertHistory::ResolvedBy).text())
                    .col(
                        ColumnDef::new(AlertHistory::ChannelsSubscribed)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(AlertHistory::ChannelsDelivered)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(AlertHistory::Occurrences).integer().not_null().default(1))
                    .col(
                        ColumnDef::new(AlertHistory::OpenedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(AlertHistory::LastSeenAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(AlertHistory::ResolvedAt).timestamp_with_time_zone())
                    .col(
                        ColumnDef::new(AlertHistory::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_alert_history_state_opened_at")
                    .table(AlertHistory::Table)
                    .col(AlertHistory::State)
                    .col(AlertHistory::OpenedAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_alert_history_event_opened_at")
                    .table(AlertHistory::Table)
                    .col(AlertHistory::Event)
                    .col(AlertHistory::OpenedAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_alert_history_key_state")
                    .table(AlertHistory::Table)
                    .col(AlertHistory::Event)
                    .col(AlertHistory::ResourceType)
                    .col(AlertHistory::ResourceId)
                    .col(AlertHistory::State)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NotificationRoute::Table)
                    .col(ColumnDef::new(NotificationRoute::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NotificationRoute::Name).text().not_null().unique_key())
                    .col(
                        ColumnDef::new(NotificationRoute::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(NotificationRoute::MatchAllEvents)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(NotificationRoute::Events).json_binary().not_null())
                    .col(
                        ColumnDef::new(NotificationRoute::MinSeverity)
                            .text()
                            .not_null()
                            .default("info"),
                    )
                    .col(
                        ColumnDef::new(NotificationRoute::MaxSeverity)
                            .text()
                            .not_null()
                            .default("error"),
                    )
                    .col(
                        ColumnDef::new(NotificationRoute::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(NotificationRoute::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NotificationRouteChannel::Table)
                    .col(ColumnDef::new(NotificationRouteChannel::RouteId).text().not_null())
                    .col(ColumnDef::new(NotificationRouteChannel::NotificationId).text().not_null())
                    .col(
                        ColumnDef::new(NotificationRouteChannel::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .primary_key(
                        Index::create()
                            .col(NotificationRouteChannel::RouteId)
                            .col(NotificationRouteChannel::NotificationId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_notification_route_channel_route")
                            .from(
                                NotificationRouteChannel::Table,
                                NotificationRouteChannel::RouteId,
                            )
                            .to(NotificationRoute::Table, NotificationRoute::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_notification_route_channel_notification")
                            .from(
                                NotificationRouteChannel::Table,
                                NotificationRouteChannel::NotificationId,
                            )
                            .to(Notification::Table, Alias::new("notificationId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_notification_route_channel_notification_id")
                    .table(NotificationRouteChannel::Table)
                    .col(NotificationRouteChannel::NotificationId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NotificationDigestSettings::Table)
                    .col(
                        ColumnDef::new(NotificationDigestSettings::Id)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::CronExpression)
                            .text()
                            .not_null()
                            .default("0 0 8 * * Mon"),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::LastSentAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::LastWindowStart)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::LastWindowEnd)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(NotificationDigestSettings::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop().table(NotificationDigestSettings::Table).if_exists().to_owned(),
            )
            .await?;

        manager
            .drop_table(Table::drop().table(NotificationRouteChannel::Table).if_exists().to_owned())
            .await?;

        manager
            .drop_table(Table::drop().table(NotificationRoute::Table).if_exists().to_owned())
            .await?;

        manager.drop_table(Table::drop().table(AlertHistory::Table).if_exists().to_owned()).await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .drop_column(Notification::WeeklyDigest)
                    .drop_column(Notification::VersionMismatch)
                    .drop_column(Notification::SwarmUnhealthy)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    SwarmUnhealthy,
    VersionMismatch,
    WeeklyDigest,
}

#[derive(DeriveIden)]
enum AlertHistory {
    Table,
    Id,
    Event,
    ResourceType,
    ResourceId,
    Severity,
    Title,
    Body,
    Fields,
    State,
    Resolution,
    ResolutionNote,
    ResolvedBy,
    ChannelsSubscribed,
    ChannelsDelivered,
    Occurrences,
    OpenedAt,
    LastSeenAt,
    ResolvedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum NotificationRoute {
    Table,
    Id,
    Name,
    Enabled,
    MatchAllEvents,
    Events,
    MinSeverity,
    MaxSeverity,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum NotificationRouteChannel {
    Table,
    RouteId,
    NotificationId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum NotificationDigestSettings {
    Table,
    Id,
    Enabled,
    CronExpression,
    LastSentAt,
    LastWindowStart,
    LastWindowEnd,
    CreatedAt,
    UpdatedAt,
}
