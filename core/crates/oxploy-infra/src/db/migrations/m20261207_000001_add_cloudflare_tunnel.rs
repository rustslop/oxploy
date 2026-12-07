//! The Cloudflare Tunnel of a server (DNS-008, P09.S09): `cloudflare_tunnel_token`
//! on `server`, the token its `cloudflared` connector runs with, stored
//! `enc:`-encrypted and NULL while the tunnel is disabled, and
//! `cloudflare_tunnel_ssh_hostname`, the public hostname of the tunnel that
//! carries the server's SSH: where it is set, SSH to the server goes through
//! `cloudflared access` instead of to `ip_address` directly.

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
                    .add_column(ColumnDef::new(Alias::new("cloudflare_tunnel_token")).text().null())
                    .add_column(
                        ColumnDef::new(Alias::new("cloudflare_tunnel_ssh_hostname")).text().null(),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("cloudflare_tunnel_ssh_hostname"))
                    .drop_column(Alias::new("cloudflare_tunnel_token"))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }
}
