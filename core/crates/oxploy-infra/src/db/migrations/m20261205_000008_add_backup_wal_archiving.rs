//! The column of `backup` that says a PostgreSQL backup keeps a continuous
//! archive (P08.S05, BAK-022).
//!
//! When it is set, every run of the backup turns WAL archiving on in the
//! database's server, takes a base backup besides its dump and puts both in the
//! destination, and the WAL the server archives after that is shipped to the
//! destination as it is written, so the database can be restored to a moment.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(
                        ColumnDef::new(Alias::new("walArchiving"))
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
                    .table(Alias::new("backup"))
                    .drop_column(Alias::new("walArchiving"))
                    .to_owned(),
            )
            .await
    }
}
