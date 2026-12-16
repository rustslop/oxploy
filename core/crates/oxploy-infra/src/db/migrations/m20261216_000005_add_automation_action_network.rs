//! `automation_action.network`: bridge (default) or host networking for
//! the script container (P20.S02). Host networking lets a script reach
//! a panel that listens on the server's loopback, as in a
//! Docker-in-Docker test stack; it is an explicit per-action opt-in
//! because it shares the server's network namespace.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("automation_action"))
                    .add_column(
                        ColumnDef::new(Alias::new("network")).text().not_null().default("bridge"),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("automation_action"))
                    .drop_column(Alias::new("network"))
                    .to_owned(),
            )
            .await
    }
}
