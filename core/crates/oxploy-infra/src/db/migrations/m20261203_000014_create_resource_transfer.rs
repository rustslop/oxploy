//! The `resource_transfer` table and the `resource_transfer` job kind (P05.S09,
//! APP-005, APP-006, DBS-024).
//!
//! A transfer is a clone of a resource, or a move of one to another server,
//! that runs as a job on the queue. The row is the checkpoint the job resumes
//! from: the phase it reached and the volumes it already copied, so that a
//! move interrupted before its verify step leaves the source intact and is
//! resumed rather than started again.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'resource_transfer'",
        )
        .await?;

        manager
            .create_table(
                Table::create()
                    .table(ResourceTransfer::Table)
                    .col(
                        ColumnDef::new(ResourceTransfer::TransferId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ResourceTransfer::Operation).text().not_null())
                    .col(ColumnDef::new(ResourceTransfer::ResourceType).text().not_null())
                    .col(ColumnDef::new(ResourceTransfer::SourceId).text().not_null())
                    .col(ColumnDef::new(ResourceTransfer::SourceAppName).text().not_null())
                    .col(ColumnDef::new(ResourceTransfer::SourceServerId).text())
                    .col(ColumnDef::new(ResourceTransfer::TargetServerId).text())
                    .col(ColumnDef::new(ResourceTransfer::TargetId).text())
                    .col(ColumnDef::new(ResourceTransfer::TargetAppName).text())
                    .col(ColumnDef::new(ResourceTransfer::CopyVolumes).boolean().not_null())
                    .col(
                        ColumnDef::new(ResourceTransfer::RemoveSourceData)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ResourceTransfer::Status)
                            .text()
                            .not_null()
                            .default("queued"),
                    )
                    .col(
                        ColumnDef::new(ResourceTransfer::Phase)
                            .text()
                            .not_null()
                            .default("pending"),
                    )
                    .col(ColumnDef::new(ResourceTransfer::CopiedVolumes).json_binary())
                    .col(ColumnDef::new(ResourceTransfer::LogPath).text())
                    .col(ColumnDef::new(ResourceTransfer::Error).text())
                    .col(
                        ColumnDef::new(ResourceTransfer::OriginalReplicas)
                            .integer()
                            .not_null()
                            .default(1),
                    )
                    .col(ColumnDef::new(ResourceTransfer::Suffix).text().not_null().default(""))
                    .col(ColumnDef::new(ResourceTransfer::EnvironmentId).text())
                    .col(
                        ColumnDef::new(ResourceTransfer::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(ResourceTransfer::UpdatedAt)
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
                    .name("idx_resource_transfer_source")
                    .table(ResourceTransfer::Table)
                    .col(ResourceTransfer::ResourceType)
                    .col(ResourceTransfer::SourceId)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(ResourceTransfer::Table).to_owned()).await?;
        // PostgreSQL cannot drop an enum value; migrations are forward-only (D-16).
        Ok(())
    }
}

#[derive(DeriveIden)]
enum ResourceTransfer {
    Table,
    #[sea_orm(iden = "transferId")]
    TransferId,
    Operation,
    ResourceType,
    #[sea_orm(iden = "sourceId")]
    SourceId,
    #[sea_orm(iden = "sourceAppName")]
    SourceAppName,
    #[sea_orm(iden = "sourceServerId")]
    SourceServerId,
    #[sea_orm(iden = "targetServerId")]
    TargetServerId,
    #[sea_orm(iden = "targetId")]
    TargetId,
    #[sea_orm(iden = "targetAppName")]
    TargetAppName,
    CopyVolumes,
    #[sea_orm(iden = "removeSourceData")]
    RemoveSourceData,
    Status,
    Phase,
    #[sea_orm(iden = "copiedVolumes")]
    CopiedVolumes,
    #[sea_orm(iden = "logPath")]
    LogPath,
    Error,
    #[sea_orm(iden = "originalReplicas")]
    OriginalReplicas,
    Suffix,
    #[sea_orm(iden = "environmentId")]
    EnvironmentId,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "updatedAt")]
    UpdatedAt,
}
