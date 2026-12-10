//! The certificate the panel is served with (P09.S18, DOM-021):
//! `certificate_id` on `web_server_settings`, NULL for the row that exists.
//! Traefik serves an uploaded certificate to whichever host its names match,
//! but a Caddy site block has to name the files it is served with, so the
//! settings of a Caddy host have to say which upload the panel uses.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(ColumnDef::new(WebServerSettings::CertificateId).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::CertificateId)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    CertificateId,
}
