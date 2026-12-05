//! The custom engine config and the init scripts of a database (P07.S04), on every table a
//! database's row is in.
//!
//! `config` is the text of the engine's own configuration file, which the deploy mounts into the
//! container. `init_scripts` is a JSON array of `{ "filename": "...", "content": "..." }`, which
//! the deploy mounts into the engine's init directory, where its image runs them on the first
//! start alone.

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
                        .add_column(ColumnDef::new(Alias::new("config")).text())
                        .add_column(ColumnDef::new(Alias::new("initScripts")).json_binary())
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
                        .drop_column(Alias::new("initScripts"))
                        .drop_column(Alias::new("config"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
