//! Adds the pre-deploy and post-deploy command hooks to `application` (P05.S08,
//! APP-010): a command and a target container for each hook.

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
                    .add_column(ColumnDef::new(Application::PreDeployCommand).text().null())
                    .add_column(ColumnDef::new(Application::PreDeployContainer).text().null())
                    .add_column(ColumnDef::new(Application::PostDeployCommand).text().null())
                    .add_column(ColumnDef::new(Application::PostDeployContainer).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::PostDeployContainer)
                    .drop_column(Application::PostDeployCommand)
                    .drop_column(Application::PreDeployContainer)
                    .drop_column(Application::PreDeployCommand)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    PreDeployCommand,
    PreDeployContainer,
    PostDeployCommand,
    PostDeployContainer,
}
