//! TLS for a database, on every table a database's row is in (DBS-020, P07.S03).
//!
//! `enableSsl` says the server speaks TLS with a certificate the internal CA of its server
//! issued. `sslMode` is what a client is told to ask of the connection: `require`, `verify-ca`
//! or `verify-full`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Every table a database's row is in.
const DATABASE_TABLES: &[&str] =
    &["postgres", "mysql", "mariadb", "mongo", "redis", "libsql", "engine_database"];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in DATABASE_TABLES {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .add_column(
                            ColumnDef::new(Alias::new("enableSsl"))
                                .boolean()
                                .not_null()
                                .default(false),
                        )
                        .add_column(
                            ColumnDef::new(Alias::new("sslMode"))
                                .text()
                                .not_null()
                                .default("verify-full"),
                        )
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in DATABASE_TABLES {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .drop_column(Alias::new("sslMode"))
                        .drop_column(Alias::new("enableSsl"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
