//! The internal CA of a server and the certificates it issues (DNS-009,
//! P09.S10): the `server_certificate` table.
//!
//! One row per certificate. The CA of a server has `is_ca` and names no
//! resource; a certificate it issued names the resource it is for in
//! `resource_kind` and `resource_id`. Two unique indexes keep one CA per
//! server and one certificate per resource. The key of each is stored
//! encrypted by the application, under `OXPLOY_DATA_KEY`. The rows of a server
//! go with the server.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ServerCertificate::Table)
                    .col(ColumnDef::new(ServerCertificate::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(ServerCertificate::ServerId).text().not_null())
                    .col(ColumnDef::new(ServerCertificate::IsCa).boolean().not_null())
                    .col(ColumnDef::new(ServerCertificate::ResourceKind).text())
                    .col(ColumnDef::new(ServerCertificate::ResourceId).text())
                    .col(ColumnDef::new(ServerCertificate::CommonName).text().not_null())
                    .col(
                        ColumnDef::new(ServerCertificate::SubjectAlternativeNames)
                            .json_binary()
                            .not_null(),
                    )
                    .col(ColumnDef::new(ServerCertificate::Certificate).text().not_null())
                    .col(ColumnDef::new(ServerCertificate::PrivateKey).text().not_null())
                    .col(
                        ColumnDef::new(ServerCertificate::ValidUntil)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(ServerCertificate::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_server_certificate_server")
                            .from(ServerCertificate::Table, ServerCertificate::ServerId)
                            .to(Server::Table, Alias::new("serverId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE UNIQUE INDEX \"idx_server_certificate_ca\" ON \"server_certificate\" \
                 (\"server_id\") WHERE \"is_ca\"",
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE UNIQUE INDEX \"idx_server_certificate_resource\" ON \"server_certificate\" \
                 (\"server_id\", \"resource_kind\", \"resource_id\") WHERE \"resource_id\" IS NOT NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(ServerCertificate::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ServerCertificate {
    Table,
    Id,
    ServerId,
    IsCa,
    ResourceKind,
    ResourceId,
    CommonName,
    SubjectAlternativeNames,
    Certificate,
    PrivateKey,
    ValidUntil,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Server {
    Table,
}
