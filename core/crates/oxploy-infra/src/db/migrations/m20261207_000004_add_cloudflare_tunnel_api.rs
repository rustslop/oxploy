//! A Cloudflare Tunnel made by Oxploy (DNS-015, P09.S30).
//!
//! `cloudflare_tunnel_id` and `cloudflare_tunnel_account_id` on `server` name
//! the tunnel Oxploy made at Cloudflare through a DNS provider, and the
//! account it is in: `disable` deletes it there, with the token of
//! `cloudflare_tunnel_dns_provider_id`, the provider that made it. All three
//! are NULL while the tunnel is disabled, and for a tunnel Cloudflare gave a
//! token for by hand.
//!
//! `server_id` on `managed_dns_record` marks the record that carries a
//! server's SSH to its tunnel: a `CNAME` at the proxied `<tunnel id>.cfargotunnel.com`.
//! The paths that make and release the records of saved domains leave such a
//! row alone; the tunnel's own enable and disable see to it.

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
                    .add_column(ColumnDef::new(Alias::new("cloudflare_tunnel_id")).text().null())
                    .add_column(
                        ColumnDef::new(Alias::new("cloudflare_tunnel_account_id")).text().null(),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("cloudflare_tunnel_dns_provider_id"))
                            .text()
                            .null(),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("managed_dns_record"))
                    .add_column(ColumnDef::new(Alias::new("server_id")).text().null())
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("managed_dns_record"))
                    .drop_column(Alias::new("server_id"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("cloudflare_tunnel_dns_provider_id"))
                    .drop_column(Alias::new("cloudflare_tunnel_account_id"))
                    .drop_column(Alias::new("cloudflare_tunnel_id"))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }
}
