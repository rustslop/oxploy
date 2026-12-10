//! The trusted proxies Oxploy wrote into the configuration of each proxy of a
//! server (OBS-039; P12.S23).
//!
//! `server_traffic.trusted_proxies` names the proxies a server takes the
//! forwarded address from. `PUT /servers/{id}/traffic` writes them into the
//! configuration of the proxy the server routes through, and a switch of proxy
//! into that of the new one, which leaves the list the other proxy was told in
//! its configuration. This column is a JSON array with, for each proxy that
//! was told a list, the proxy and the proxies its configuration names as
//! Oxploy wrote them last: none where Oxploy took them out. A switch to a
//! proxy whose configuration still names some, where the server names none
//! now, takes them out.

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
                        ColumnDef::new(Alias::new("trusted_proxies_written"))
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
                    .drop_column(Alias::new("trusted_proxies_written"))
                    .to_owned(),
            )
            .await
    }
}
