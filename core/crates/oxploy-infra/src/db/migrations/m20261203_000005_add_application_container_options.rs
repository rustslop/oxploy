//! Adds remaining container options to `application`, Sysbox installation state
//! to `server`, and privileged container option gate to `web_server_settings`
//! (P04.S06: RUN-008, RUN-026, RUN-027, RUN-028, RUN-029, RUN-030, RUN-031).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(ColumnDef::new(Application::LimitsMemorySwap).text().null())
                    .add_column(
                        ColumnDef::new(Application::LimitsMemorySwappiness).integer().null(),
                    )
                    .add_column(ColumnDef::new(Application::LimitsCpuset).text().null())
                    .add_column(ColumnDef::new(Application::LimitsCpuShares).integer().null())
                    .add_column(ColumnDef::new(Application::CustomDockerRunOptions).text().null())
                    .add_column(ColumnDef::new(Application::CustomLabels).json_binary().null())
                    .add_column(
                        ColumnDef::new(Application::CustomNetworkAliases).json_binary().null(),
                    )
                    .add_column(
                        ColumnDef::new(Application::GpuEnabled).boolean().not_null().default(false),
                    )
                    .add_column(ColumnDef::new(Application::GpuDriver).text().null())
                    .add_column(ColumnDef::new(Application::GpuCount).text().null())
                    .add_column(ColumnDef::new(Application::GpuDeviceIds).json_binary().null())
                    .add_column(ColumnDef::new(Application::GpuOptions).text().null())
                    .add_column(ColumnDef::new(Application::ContainerRuntime).text().null())
                    .add_column(
                        ColumnDef::new(Application::IsConsistentContainerNameEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(ColumnDef::new(Application::CustomContainerName).text().null())
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(
                        ColumnDef::new(Server::SysboxInstalled).boolean().not_null().default(false),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::AllowPrivilegedContainerOptions)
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
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::AllowPrivilegedContainerOptions)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Server::SysboxInstalled)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::CustomContainerName)
                    .drop_column(Application::IsConsistentContainerNameEnabled)
                    .drop_column(Application::ContainerRuntime)
                    .drop_column(Application::GpuOptions)
                    .drop_column(Application::GpuDeviceIds)
                    .drop_column(Application::GpuCount)
                    .drop_column(Application::GpuDriver)
                    .drop_column(Application::GpuEnabled)
                    .drop_column(Application::CustomNetworkAliases)
                    .drop_column(Application::CustomLabels)
                    .drop_column(Application::CustomDockerRunOptions)
                    .drop_column(Application::LimitsCpuShares)
                    .drop_column(Application::LimitsCpuset)
                    .drop_column(Application::LimitsMemorySwappiness)
                    .drop_column(Application::LimitsMemorySwap)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    LimitsMemorySwap,
    LimitsMemorySwappiness,
    LimitsCpuset,
    LimitsCpuShares,
    CustomDockerRunOptions,
    CustomLabels,
    CustomNetworkAliases,
    GpuEnabled,
    GpuDriver,
    GpuCount,
    GpuDeviceIds,
    GpuOptions,
    ContainerRuntime,
    IsConsistentContainerNameEnabled,
    CustomContainerName,
}

#[derive(DeriveIden)]
enum Server {
    Table,
    SysboxInstalled,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    AllowPrivilegedContainerOptions,
}
