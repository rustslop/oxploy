//! Terminal controls and the registries of a server (SRV-020, SRV-023,
//! P11.S06).
//!
//! `terminalEnabled` on `server` says whether a terminal of the panel may
//! open a shell on the server. It is on by default: the terminal was open to
//! every server before. `terminalAllowedIps` is the allow-list of the
//! addresses a terminal may connect from, each an address or a network;
//! `NULL` and an empty list let every address in.
//!
//! `server_registry` attaches a registry to a server. A deploy on the server
//! logs into every registry attached to it, so an image of a private
//! registry pulls there without the application naming the registry.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .add_column(
                        ColumnDef::new(Alias::new("terminalEnabled"))
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("terminalAllowedIps")).json_binary().null(),
                    )
                    .to_owned(),
            )
            .await?;

        let server_registry = Alias::new("server_registry");
        let server_id = Alias::new("serverId");
        let registry_id = Alias::new("registryId");
        manager
            .create_table(
                Table::create()
                    .table(server_registry.clone())
                    .col(ColumnDef::new(server_id.clone()).text().not_null())
                    .col(ColumnDef::new(registry_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("createdAt")).text().not_null())
                    .primary_key(Index::create().col(server_id.clone()).col(registry_id.clone()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_server_registry_server")
                            .from(server_registry.clone(), server_id.clone())
                            .to(Alias::new("server"), server_id.clone())
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_server_registry_registry")
                            .from(server_registry.clone(), registry_id.clone())
                            .to(Alias::new("registry"), registry_id.clone())
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Alias::new("server_registry")).to_owned()).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("terminalAllowedIps"))
                    .drop_column(Alias::new("terminalEnabled"))
                    .to_owned(),
            )
            .await
    }
}
