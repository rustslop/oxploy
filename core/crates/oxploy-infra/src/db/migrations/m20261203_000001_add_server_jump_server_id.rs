//! Adds nullable `jump_server_id` to `server` so a remote server can be
//! reached over an SSH jump host (`russh` direct-tcpip forwarding) (EXE-014,
//! P03.S07).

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
                    .add_column(ColumnDef::new(Alias::new("jump_server_id")).text().null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_server_jump_server_id")
                    .from(Server::Table, Alias::new("jump_server_id"))
                    .to(Server::Table, Alias::new("serverId"))
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_foreign_key(
                ForeignKey::drop().name("fk_server_jump_server_id").table(Server::Table).to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Alias::new("jump_server_id"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
}
