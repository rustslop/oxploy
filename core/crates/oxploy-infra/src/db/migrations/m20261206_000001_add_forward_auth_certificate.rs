//! The certificate the auth service of a server is served with (P09.S16,
//! PRX-027): `certificate_id` on `forward_auth_settings`, NULL for every row
//! that exists. The auth domain is a site of its own, so on Caddy it has to
//! name the files of an uploaded certificate as a domain does; Traefik keeps
//! choosing one by the names it covers.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(ForwardAuthSettings::Table)
                    .add_column(ColumnDef::new(ForwardAuthSettings::CertificateId).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(ForwardAuthSettings::Table)
                    .drop_column(ForwardAuthSettings::CertificateId)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum ForwardAuthSettings {
    Table,
    CertificateId,
}
