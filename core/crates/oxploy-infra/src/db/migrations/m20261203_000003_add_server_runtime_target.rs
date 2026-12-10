//! Adds `runtime_target` (`swarm` | `standalone`) to `server` per D-07
//! (RUN-022, RUN-023, P04.S04).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("runtime_target"))
                            .text()
                            .not_null()
                            .default("swarm"),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Alias::new("runtime_target"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
}
