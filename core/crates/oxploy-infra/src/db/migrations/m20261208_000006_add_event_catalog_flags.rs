//! The flags of six more events on `notification` (P13.S01).
//!
//! A channel is told of an event when the flag of that event is set on its
//! row. This adds the flags of `backup_failed` (NTF-011),
//! `server_unreachable` (NTF-012), `high_disk_usage` (NTF-013),
//! `certificate_expiring` (NTF-016), `api_token_expiring` (NTF-017) and
//! `scheduled_task` (NTF-018). Each is off by default, as for every event
//! after the first ones: a channel is told of these once it turns them on.
//!
//! The columns are named in snake_case, which is what `DeriveIden` makes of
//! the variant names below and what the entity reads.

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
                        ColumnDef::new(Notification::BackupFailed)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::ServerUnreachable)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::HighDiskUsage)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::CertificateExpiring)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::ApiTokenExpiring)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::ScheduledTask)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .drop_column(Notification::ScheduledTask)
                    .drop_column(Notification::ApiTokenExpiring)
                    .drop_column(Notification::CertificateExpiring)
                    .drop_column(Notification::HighDiskUsage)
                    .drop_column(Notification::ServerUnreachable)
                    .drop_column(Notification::BackupFailed)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    BackupFailed,
    ServerUnreachable,
    HighDiskUsage,
    CertificateExpiring,
    ApiTokenExpiring,
    ScheduledTask,
}
