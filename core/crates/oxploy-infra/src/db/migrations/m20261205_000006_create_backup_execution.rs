//! The `backup_execution` table: the history of backup runs (P08.S01, BAK-012).
//!
//! One row is one run of a `backup` job, whether its schedule or a user
//! started it. The row is written with the job, so a run that never reaches a
//! worker, because it was cancelled while it waited or lost with its worker,
//! is in the history too, and the queue keeps its status, its error and how
//! long it ran in step with the job (`sync_backup_execution` in
//! `oxploy-jobs/src/queue.rs`). The job writes the size and the key of the
//! file it uploaded.
//!
//! `status` is the queue's own `job_status`: a run is where its job is. The
//! rows go with the backup they belong to.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(BackupExecution::Table)
                    .col(ColumnDef::new(BackupExecution::JobId).text().not_null().primary_key())
                    .col(ColumnDef::new(BackupExecution::BackupId).text().not_null())
                    .col(ColumnDef::new(BackupExecution::DeploymentId).text())
                    .col(
                        ColumnDef::new(BackupExecution::Status)
                            .custom(Alias::new("job_status"))
                            .not_null()
                            .default("queued"),
                    )
                    .col(ColumnDef::new(BackupExecution::SizeBytes).big_integer())
                    .col(
                        ColumnDef::new(BackupExecution::DurationMs)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(BackupExecution::FileKey).text())
                    .col(ColumnDef::new(BackupExecution::Error).text())
                    .col(
                        ColumnDef::new(BackupExecution::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(BackupExecution::StartedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(BackupExecution::FinishedAt).timestamp_with_time_zone())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_backup_execution_backup")
                            .from(BackupExecution::Table, BackupExecution::BackupId)
                            .to(Alias::new("backup"), Alias::new("backupId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_backup_execution_backup")
                    .table(BackupExecution::Table)
                    .col(BackupExecution::BackupId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(BackupExecution::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum BackupExecution {
    Table,
    JobId,
    BackupId,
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
