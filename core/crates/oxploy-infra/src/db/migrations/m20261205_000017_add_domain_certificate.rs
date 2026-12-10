//! The certificate a domain names (P09.S13, PRX-023): `certificate_id` on
//! `domain`, NULL for every row that exists. Traefik serves an uploaded
//! certificate to whichever host its names match, but a Caddy site block has
//! to name the files it is served with, so a domain of a Caddy server has to
//! say which upload it uses.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Domain::Table)
                    .add_column(ColumnDef::new(Domain::CertificateId).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter().table(Domain::Table).drop_column(Domain::CertificateId).to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Domain {
    Table,
    CertificateId,
}
