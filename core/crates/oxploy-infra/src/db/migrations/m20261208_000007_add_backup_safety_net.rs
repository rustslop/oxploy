//! Columns for the backup safety net (P08.S04: BAK-013, BAK-014, BAK-015).
//!
//! - `destination`: `is_usable`, `unusable_since`, `last_error`,
//!   `last_checked_at`, and `alert_sent_at` track S3 storage health so a
//!   failing destination is marked unusable, produces one alert until it
//!   recovers, and is re-tested hourly.
//! - `backup` and `volume_backup`: `replica_destination_id` names an optional
//!   second S3 destination (ON DELETE SET NULL), and `last_success_at` /
//!   `missing_alert_sent_at` (plus `created_at` on `backup`) let the hourly
//!   missed-backup job tell when a schedule has no success within 1.5 times
//!   its interval without re-alerting every hour.
//! - `backup_execution`: `replica_destination_id`, `replica_uploaded`, and
//!   `replica_warning` record whether the replica copy succeeded or failed as
//!   a warning.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Destination::Table)
                    .add_column(
                        ColumnDef::new(Destination::IsUsable).boolean().not_null().default(true),
                    )
                    .add_column(
                        ColumnDef::new(Destination::UnusableSince)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .add_column(ColumnDef::new(Destination::LastError).text().null())
                    .add_column(
                        ColumnDef::new(Destination::LastCheckedAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .add_column(
                        ColumnDef::new(Destination::AlertSentAt).timestamp_with_time_zone().null(),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Backup::Table)
                    .add_column(ColumnDef::new(Backup::ReplicaDestinationId).text().null())
                    .add_column(
                        ColumnDef::new(Backup::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .add_column(
                        ColumnDef::new(Backup::LastSuccessAt).timestamp_with_time_zone().null(),
                    )
                    .add_column(
                        ColumnDef::new(Backup::MissingAlertSentAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_backup_replica_destination")
                    .from(Backup::Table, Backup::ReplicaDestinationId)
                    .to(Destination::Table, Alias::new("destinationId"))
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(VolumeBackup::Table)
                    .add_column(ColumnDef::new(VolumeBackup::ReplicaDestinationId).text().null())
                    .add_column(
                        ColumnDef::new(VolumeBackup::LastSuccessAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .add_column(
                        ColumnDef::new(VolumeBackup::MissingAlertSentAt)
                            .timestamp_with_time_zone()
                            .null(),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_volume_backup_replica_destination")
                    .from(VolumeBackup::Table, VolumeBackup::ReplicaDestinationId)
                    .to(Destination::Table, Alias::new("destinationId"))
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(BackupExecution::Table)
                    .add_column(ColumnDef::new(BackupExecution::ReplicaDestinationId).text().null())
                    .add_column(ColumnDef::new(BackupExecution::ReplicaUploaded).boolean().null())
                    .add_column(ColumnDef::new(BackupExecution::ReplicaWarning).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(BackupExecution::Table)
                    .drop_column(BackupExecution::ReplicaWarning)
                    .drop_column(BackupExecution::ReplicaUploaded)
                    .drop_column(BackupExecution::ReplicaDestinationId)
                    .to_owned(),
            )
            .await?;

        manager
            .drop_foreign_key(
                ForeignKey::drop()
                    .name("fk_volume_backup_replica_destination")
                    .table(VolumeBackup::Table)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(VolumeBackup::Table)
                    .drop_column(VolumeBackup::MissingAlertSentAt)
                    .drop_column(VolumeBackup::LastSuccessAt)
                    .drop_column(VolumeBackup::ReplicaDestinationId)
                    .to_owned(),
            )
            .await?;

        manager
            .drop_foreign_key(
                ForeignKey::drop()
                    .name("fk_backup_replica_destination")
                    .table(Backup::Table)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Backup::Table)
                    .drop_column(Backup::MissingAlertSentAt)
                    .drop_column(Backup::LastSuccessAt)
                    .drop_column(Backup::CreatedAt)
                    .drop_column(Backup::ReplicaDestinationId)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Destination::Table)
                    .drop_column(Destination::AlertSentAt)
                    .drop_column(Destination::LastCheckedAt)
                    .drop_column(Destination::LastError)
                    .drop_column(Destination::UnusableSince)
                    .drop_column(Destination::IsUsable)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Destination {
    Table,
    IsUsable,
    UnusableSince,
    LastError,
    LastCheckedAt,
    AlertSentAt,
}

#[derive(DeriveIden)]
enum Backup {
    Table,
    ReplicaDestinationId,
    CreatedAt,
    LastSuccessAt,
    MissingAlertSentAt,
}

#[derive(DeriveIden)]
enum VolumeBackup {
    Table,
    ReplicaDestinationId,
    LastSuccessAt,
    MissingAlertSentAt,
}

#[derive(DeriveIden)]
enum BackupExecution {
    Table,
    ReplicaDestinationId,
    ReplicaUploaded,
    ReplicaWarning,
}
