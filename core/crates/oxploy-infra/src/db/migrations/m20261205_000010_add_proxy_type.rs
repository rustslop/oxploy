//! The proxy a server routes through (P09.S01, D-08): `proxy_type` on
//! `server`, and on the `web_server_settings` row for the local host, which
//! has no row of its own in `server`. Both default to `traefik`, the proxy
//! every install had before this migration, so nothing changes on upgrade.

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
                        .add_column(
                            ColumnDef::new(Alias::new("proxy_type"))
                                .text()
                                .not_null()
                                .default("traefik"),
                        )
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
                        .drop_column(Alias::new("proxy_type"))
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
