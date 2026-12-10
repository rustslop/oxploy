//! Manual webhook secrets of an application (P10.S04, GIT-014 and GIT-021):
//! five nullable text columns on `application`, one for each host whose push
//! webhook may deploy an application that names no connected account. Each
//! holds the secret the host signs its deliveries with, encrypted under
//! `OXPLOY_DATA_KEY` where one is set. A row with none set deploys from no
//! webhook signed with a manual secret.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let table = Application::Table;
        manager
            .alter_table(
                Table::alter()
                    .table(table)
                    .add_column(
                        ColumnDef::new(Application::ManualWebhookSecretGithub).text().null(),
                    )
                    .add_column(
                        ColumnDef::new(Application::ManualWebhookSecretGitlab).text().null(),
                    )
                    .add_column(ColumnDef::new(Application::ManualWebhookSecretGitea).text().null())
                    .add_column(
                        ColumnDef::new(Application::ManualWebhookSecretBitbucket).text().null(),
                    )
                    .add_column(
                        ColumnDef::new(Application::ManualWebhookSecretSoftServe).text().null(),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::ManualWebhookSecretGithub)
                    .drop_column(Application::ManualWebhookSecretGitlab)
                    .drop_column(Application::ManualWebhookSecretGitea)
                    .drop_column(Application::ManualWebhookSecretBitbucket)
                    .drop_column(Application::ManualWebhookSecretSoftServe)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    #[sea_orm(iden = "manualWebhookSecretGithub")]
    ManualWebhookSecretGithub,
    #[sea_orm(iden = "manualWebhookSecretGitlab")]
    ManualWebhookSecretGitlab,
    #[sea_orm(iden = "manualWebhookSecretGitea")]
    ManualWebhookSecretGitea,
    #[sea_orm(iden = "manualWebhookSecretBitbucket")]
    ManualWebhookSecretBitbucket,
    #[sea_orm(iden = "manualWebhookSecretSoftServe")]
    ManualWebhookSecretSoftServe,
}
