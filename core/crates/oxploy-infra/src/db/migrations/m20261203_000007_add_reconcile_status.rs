//! Live resource status (RUN-032, RUN-033, P04.S08).
//!
//! Adds `degraded`, `exited` and `restarting` to `application_status`, the
//! enum every resource status column uses; the `resource_status` table, where
//! the status poller keeps what it cannot read back from Docker (restart
//! count, whether the restart limit was already acted on, and the generation
//! the count belongs to); `web_server_settings.max_restart_count`; and two
//! flags on `notification`: `container_status_changed` and
//! `restart_limit_reached`.

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for value in ["degraded", "exited", "restarting"] {
            db.execute_unprepared(&format!(
                "ALTER TYPE \"application_status\" ADD VALUE IF NOT EXISTS '{value}'"
            ))
            .await?;
        }

        manager
            .create_table(
                Table::create()
                    .table(ResourceStatus::Table)
                    .col(ColumnDef::new(ResourceStatus::ResourceType).text().not_null())
                    .col(ColumnDef::new(ResourceStatus::ResourceId).text().not_null())
                    .col(
                        ColumnDef::new(ResourceStatus::RestartCount)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(ResourceStatus::RestartLimitReached)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ResourceStatus::LastRestartAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(ResourceStatus::Generation).text())
                    .primary_key(
                        Index::create()
                            .col(ResourceStatus::ResourceType)
                            .col(ResourceStatus::ResourceId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::MaxRestartCount)
                            .integer()
                            .not_null()
                            .default(5),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::ContainerStatusChanged)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Notification::RestartLimitReached)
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
                    .drop_column(Notification::RestartLimitReached)
                    .drop_column(Notification::ContainerStatusChanged)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::MaxRestartCount)
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(ResourceStatus::Table).to_owned()).await?;
        // PostgreSQL cannot drop an enum value in place; migrations are
        // forward-only (D-16).
        Ok(())
    }
}

#[derive(DeriveIden)]
enum ResourceStatus {
    Table,
    #[sea_orm(iden = "resourceType")]
    ResourceType,
    #[sea_orm(iden = "resourceId")]
    ResourceId,
    RestartCount,
    RestartLimitReached,
    LastRestartAt,
    Generation,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    MaxRestartCount,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    ContainerStatusChanged,
    RestartLimitReached,
}
