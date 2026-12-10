//! Per-event Telegram forum topic thread IDs on `telegram` (P13.S03, NTF-026).
//!
//! Adds a nullable JSONB map (`event_thread_ids`) keyed by the snake_case
//! event name from `NotificationEvent::as_str` (for example
//! `{"app_deploy": "42", "backup_failed": "99"}`). When an event has no entry
//! in `event_thread_ids`, dispatch falls back to `message_thread_id`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Telegram::Table)
                    .add_column(ColumnDef::new(Telegram::EventThreadIds).json_binary())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Telegram::Table)
                    .drop_column(Telegram::EventThreadIds)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Telegram {
    Table,
    EventThreadIds,
}
