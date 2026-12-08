//! The proxies a server takes the forwarded address from (OBS-027; P12.S11).
//!
//! `server_traffic.trusted_proxies` is a JSON array of addresses and of
//! networks in the form `address/prefix`. Traefik takes `X-Forwarded-For` from
//! those alone, and where the peer of a request is one of them the visitor is
//! the address that was forwarded; from any other peer the header is ignored.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server_traffic"))
                    .add_column(
                        ColumnDef::new(Alias::new("trusted_proxies"))
                            .json_binary()
                            .not_null()
                            .default("[]"),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server_traffic"))
                    .drop_column(Alias::new("trusted_proxies"))
                    .to_owned(),
            )
            .await
    }
}
