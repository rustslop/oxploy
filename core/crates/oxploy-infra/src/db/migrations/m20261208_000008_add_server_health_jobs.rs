//! Server health checks and Docker cleanup execution history
//! (SRV-013, SRV-014, SRV-018; P11.S05).
//!
//! `server_health` holds, per server (`local` for the panel host, or a remote
//! server's id), the reachability state and alert flags, the disk usage reading
//! and alert threshold/hysteresis state, and the Docker cleanup disk threshold
//! settings. Neither table carries a foreign key to `server` because `local`
//! has no row in `server`.
//!
//! `docker_cleanup_execution` records every Docker cleanup run (scheduled,
//! disk-threshold triggered, or manual), including disk usage before and after,
//! removed counts, freed bytes, status, and summary message.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ServerHealth::Table)
                    .col(ColumnDef::new(ServerHealth::ServerId).text().not_null().primary_key())
                    .col(
                        ColumnDef::new(ServerHealth::IsReachable)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(ColumnDef::new(ServerHealth::IsUsable).boolean().not_null().default(true))
                    .col(
                        ColumnDef::new(ServerHealth::UnreachableCount)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::UnreachableThreshold)
                            .integer()
                            .not_null()
                            .default(2),
                    )
                    .col(ColumnDef::new(ServerHealth::UnreachableSince).timestamp_with_time_zone())
                    .col(
                        ColumnDef::new(ServerHealth::UnreachableAlertSent)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ServerHealth::LastReachabilityError).text())
                    .col(
                        ColumnDef::new(ServerHealth::LastReachabilityCheckedAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::ReachabilityCheckIntervalSecs)
                            .integer()
                            .not_null()
                            .default(60),
                    )
                    .col(ColumnDef::new(ServerHealth::DiskUsagePercent).integer())
                    .col(ColumnDef::new(ServerHealth::DiskMount).text().not_null().default("/"))
                    .col(
                        ColumnDef::new(ServerHealth::DiskAlertThreshold)
                            .integer()
                            .not_null()
                            .default(80),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::DiskAlertActive)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ServerHealth::LastDiskAlertAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ServerHealth::LastDiskCheckedAt).timestamp_with_time_zone())
                    .col(
                        ColumnDef::new(ServerHealth::DiskCheckIntervalSecs)
                            .integer()
                            .not_null()
                            .default(300),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::DockerCleanupThreshold)
                            .integer()
                            .not_null()
                            .default(80),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::AutoCleanupOnThreshold)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::ForceDockerCleanup)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::DeleteUnusedVolumes)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::DeleteUnusedNetworks)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::LastCleanupTriggeredAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(ServerHealth::UpdatedAt)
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
                    .table(DockerCleanupExecution::Table)
                    .col(ColumnDef::new(DockerCleanupExecution::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(DockerCleanupExecution::ServerId).text().not_null())
                    .col(ColumnDef::new(DockerCleanupExecution::JobId).text())
                    .col(
                        ColumnDef::new(DockerCleanupExecution::Trigger)
                            .text()
                            .not_null()
                            .default("schedule"),
                    )
                    .col(
                        ColumnDef::new(DockerCleanupExecution::Status)
                            .text()
                            .not_null()
                            .default("running"),
                    )
                    .col(ColumnDef::new(DockerCleanupExecution::DiskUsageBefore).integer())
                    .col(ColumnDef::new(DockerCleanupExecution::DiskUsageAfter).integer())
                    .col(
                        ColumnDef::new(DockerCleanupExecution::ContainersRemoved)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(DockerCleanupExecution::ImagesRemoved)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(DockerCleanupExecution::BytesFreed)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(DockerCleanupExecution::Message).text())
                    .col(
                        ColumnDef::new(DockerCleanupExecution::StartedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(DockerCleanupExecution::FinishedAt)
                            .timestamp_with_time_zone(),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_docker_cleanup_execution_server_started")
                    .table(DockerCleanupExecution::Table)
                    .col(DockerCleanupExecution::ServerId)
                    .col(DockerCleanupExecution::StartedAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(DockerCleanupExecution::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ServerHealth::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ServerHealth {
    Table,
    ServerId,
    IsReachable,
    IsUsable,
    UnreachableCount,
    UnreachableThreshold,
    UnreachableSince,
    UnreachableAlertSent,
    LastReachabilityError,
    LastReachabilityCheckedAt,
    ReachabilityCheckIntervalSecs,
    DiskUsagePercent,
    DiskMount,
    DiskAlertThreshold,
    DiskAlertActive,
    LastDiskAlertAt,
    LastDiskCheckedAt,
    DiskCheckIntervalSecs,
    DockerCleanupThreshold,
    AutoCleanupOnThreshold,
    ForceDockerCleanup,
    DeleteUnusedVolumes,
    DeleteUnusedNetworks,
    LastCleanupTriggeredAt,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum DockerCleanupExecution {
    Table,
    Id,
    ServerId,
    JobId,
    Trigger,
    Status,
    DiskUsageBefore,
    DiskUsageAfter,
    ContainersRemoved,
    ImagesRemoved,
    BytesFreed,
    Message,
    StartedAt,
    FinishedAt,
}
