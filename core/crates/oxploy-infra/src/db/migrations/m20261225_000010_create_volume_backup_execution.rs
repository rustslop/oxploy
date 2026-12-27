use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(VolumeBackupExecution::Table)
                    .col(
                        ColumnDef::new(VolumeBackupExecution::JobId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(VolumeBackupExecution::VolumeBackupId).text().not_null())
                    .col(ColumnDef::new(VolumeBackupExecution::DeploymentId).text())
                    .col(
                        ColumnDef::new(VolumeBackupExecution::Status)
                            .custom(Alias::new("job_status"))
                            .not_null()
                            .default("queued"),
                    )
                    .col(ColumnDef::new(VolumeBackupExecution::SizeBytes).big_integer())
                    .col(
                        ColumnDef::new(VolumeBackupExecution::DurationMs)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(VolumeBackupExecution::FileKey).text())
                    .col(ColumnDef::new(VolumeBackupExecution::Error).text())
                    .col(
                        ColumnDef::new(VolumeBackupExecution::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(VolumeBackupExecution::StartedAt).timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(VolumeBackupExecution::FinishedAt)
                            .timestamp_with_time_zone(),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_volume_backup_execution_volume_backup")
                            .from(
                                VolumeBackupExecution::Table,
                                VolumeBackupExecution::VolumeBackupId,
                            )
                            .to(Alias::new("volume_backup"), Alias::new("volumeBackupId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_volume_backup_execution_volume_backup")
                    .table(VolumeBackupExecution::Table)
                    .col(VolumeBackupExecution::VolumeBackupId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(VolumeBackupExecution::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum VolumeBackupExecution {
    Table,
    JobId,
    VolumeBackupId,
    DeploymentId,
    Status,
    SizeBytes,
    DurationMs,
    FileKey,
    Error,
    CreatedAt,
    StartedAt,
    FinishedAt,
}
