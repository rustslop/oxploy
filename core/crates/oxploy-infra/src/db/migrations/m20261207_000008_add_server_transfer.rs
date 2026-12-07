//! Moving a server from one Oxploy instance to another (SRV-022, P11.S09).
//!
//! `server_transfer` has one row per server that is being moved, or was: on
//! the instance that gives the server away, and on the one that takes it.
//! `server_import` has one row per import an instance was asked to take,
//! from the check that gives the other instance its key until the import
//! ends. `instance_signing_key` holds the key pair an instance signs what it
//! hands to another instance with; the private half is stored `enc:`-encrypted.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'server_transfer'")
            .await?;

        let transfer = Alias::new("server_transfer");
        let server_id = Alias::new("serverId");
        manager
            .create_table(
                Table::create()
                    .table(transfer.clone())
                    .col(ColumnDef::new(server_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("status")).text().not_null())
                    .col(ColumnDef::new(Alias::new("otherInstanceUrl")).text().null())
                    .col(ColumnDef::new(Alias::new("otherInstanceKey")).text().null())
                    .col(ColumnDef::new(Alias::new("exportId")).text().null())
                    .col(ColumnDef::new(Alias::new("error")).text().null())
                    .col(ColumnDef::new(Alias::new("startedAt")).big_integer().null())
                    .col(ColumnDef::new(Alias::new("finishedAt")).big_integer().null())
                    .primary_key(Index::create().col(server_id.clone()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_server_transfer_server")
                            .from(transfer.clone(), server_id.clone())
                            .to(Alias::new("server"), server_id.clone())
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        let import = Alias::new("server_import");
        let export_id = Alias::new("exportId");
        manager
            .create_table(
                Table::create()
                    .table(import.clone())
                    .col(ColumnDef::new(export_id.clone()).text().not_null())
                    .col(ColumnDef::new(server_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("organizationId")).text().not_null())
                    .col(ColumnDef::new(Alias::new("sourceUrl")).text().null())
                    .col(ColumnDef::new(Alias::new("publicKey")).text().not_null())
                    .col(ColumnDef::new(Alias::new("privateKey")).text().not_null())
                    .col(ColumnDef::new(Alias::new("importKey")).text().not_null())
                    .col(ColumnDef::new(Alias::new("status")).text().not_null())
                    .col(ColumnDef::new(Alias::new("error")).text().null())
                    .col(ColumnDef::new(Alias::new("createdAt")).big_integer().not_null())
                    .col(ColumnDef::new(Alias::new("expiresAt")).big_integer().not_null())
                    .primary_key(Index::create().col(export_id.clone()))
                    .to_owned(),
            )
            .await?;

        let signing = Alias::new("instance_signing_key");
        manager
            .create_table(
                Table::create()
                    .table(signing.clone())
                    .col(ColumnDef::new(Alias::new("id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("publicKey")).text().not_null())
                    .col(ColumnDef::new(Alias::new("privateKey")).text().not_null())
                    .col(ColumnDef::new(Alias::new("createdAt")).big_integer().not_null())
                    .primary_key(Index::create().col(Alias::new("id")))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["instance_signing_key", "server_import", "server_transfer"] {
            manager.drop_table(Table::drop().table(Alias::new(table)).to_owned()).await?;
        }
        Ok(())
    }
}
