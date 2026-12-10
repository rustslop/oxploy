//! Persistent notification throttling and alert state tracking
//! (NTF-019, NTF-020; P13.S02).
//!
//! `notification_throttle` holds one row per `(event, resource_type, resource_id)`:
//! whether the condition is currently `firing` or `ok`, when the current firing
//! episode started, when the last alert was sent (for re-alert intervals), when
//! recovery was last sent, how many consecutive firing observations arrived in
//! this episode, and a short summary of the most recent firing detail. Keeping
//! this state in Postgres ensures restarts do not re-send active alerts or lose
//! pending recoveries.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(NotificationThrottle::Table)
                    .col(ColumnDef::new(NotificationThrottle::Event).text().not_null())
                    .col(ColumnDef::new(NotificationThrottle::ResourceType).text().not_null())
                    .col(ColumnDef::new(NotificationThrottle::ResourceId).text().not_null())
                    .col(
                        ColumnDef::new(NotificationThrottle::State).text().not_null().default("ok"),
                    )
                    .col(
                        ColumnDef::new(NotificationThrottle::FirstTriggeredAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationThrottle::LastSentAt).timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationThrottle::LastRecoveredAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(NotificationThrottle::ConsecutiveTriggers)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(NotificationThrottle::LastDetail).text())
                    .col(
                        ColumnDef::new(NotificationThrottle::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .primary_key(
                        Index::create()
                            .col(NotificationThrottle::Event)
                            .col(NotificationThrottle::ResourceType)
                            .col(NotificationThrottle::ResourceId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_notification_throttle_resource")
                    .table(NotificationThrottle::Table)
                    .col(NotificationThrottle::ResourceType)
                    .col(NotificationThrottle::ResourceId)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(NotificationThrottle::Table).if_exists().to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum NotificationThrottle {
    Table,
    Event,
    ResourceType,
    ResourceId,
    State,
    FirstTriggeredAt,
    LastSentAt,
    LastRecoveredAt,
    ConsecutiveTriggers,
    LastDetail,
    UpdatedAt,
}
