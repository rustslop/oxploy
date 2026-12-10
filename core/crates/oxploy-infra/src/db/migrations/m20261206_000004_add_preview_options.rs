//! Preview options of an application (P05.S06, PRV-008 and PRV-009).
//!
//! Two nullable columns on `application`: the template a preview's address is
//! made from, with `{{pr_id}}` and `{{domain}}`, and whether a pull request
//! from anyone's fork gets a preview. A row that names no template is served
//! the default one.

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
                    .add_column(ColumnDef::new(Application::PreviewUrlTemplate).text().null())
                    .add_column(
                        ColumnDef::new(Application::IsPrDeploymentsPublicEnabled).boolean().null(),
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
                    .drop_column(Application::PreviewUrlTemplate)
                    .drop_column(Application::IsPrDeploymentsPublicEnabled)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    #[sea_orm(iden = "previewUrlTemplate")]
    PreviewUrlTemplate,
    #[sea_orm(iden = "isPrDeploymentsPublicEnabled")]
    IsPrDeploymentsPublicEnabled,
}
