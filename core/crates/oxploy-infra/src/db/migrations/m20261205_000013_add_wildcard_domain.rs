//! The wildcard domain of a server (P09.S05, DOM-013): `wildcard_domain` on
//! `server`, and on the `web_server_settings` row for the local host, which
//! has no row of its own in `server`. Both stay NULL by default, and a server
//! without one generates its default URLs under `traefik.me`, as every install
//! did before this migration.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [Server::Table.to_string(), WebServerSettings::Table.to_string()] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(&table))
                        .add_column(ColumnDef::new(Alias::new("wildcard_domain")).text().null())
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [Server::Table.to_string(), WebServerSettings::Table.to_string()] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(&table))
                        .drop_column(Alias::new("wildcard_domain"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}
