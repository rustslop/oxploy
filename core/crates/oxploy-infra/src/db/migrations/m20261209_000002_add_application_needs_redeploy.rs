//! `application.needs_redeploy`: a shared variable changed under a running
//! application (P15.S01, ENV-004).
//!
//! A change to the variables of a team or of a server sets this on every
//! application that receives one of the keys it changed. Nothing redeploys on
//! its own: the deploy of the application that then succeeds clears it, and a
//! preview deploy, which leaves the production service alone, does not.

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
                    .add_column(
                        ColumnDef::new(Application::NeedsRedeploy)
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
                    .table(Application::Table)
                    .drop_column(Application::NeedsRedeploy)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    NeedsRedeploy,
}
