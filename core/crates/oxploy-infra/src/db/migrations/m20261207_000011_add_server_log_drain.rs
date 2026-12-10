//! The log drain of a server (OBS-014, OBS-015, OBS-016, OBS-017; P12.S04).
//!
//! `logDrain` on `server` is the settings of the drain as one JSON object, or
//! `NULL` where none was saved: which drain it is (`axiom`, `newrelic`,
//! `cloudwatch`, `custom` or `none`) and what that drain needs. The keys
//! inside it are `enc:`-encrypted under `OXPLOY_DATA_KEY`, as
//! `cloudflare_tunnel_token` is, so the column needs no encryption of its
//! own.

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
                    .add_column(ColumnDef::new(Alias::new("logDrain")).json_binary().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("logDrain"))
                    .to_owned(),
            )
            .await
    }
}
