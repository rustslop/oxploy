//! The metrics agent of a server (OBS-006, OBS-007, OBS-008, P12.S01).
//!
//! `oxploy-agent` runs as a container Oxploy manages on a remote server and
//! pushes what it reads of the host and its containers to the panel, with a
//! token of its own. `agentTokenHash` on `server` is the SHA-256 of that
//! token, and `NULL` while none is issued: a hash cannot stand in for the
//! token, so the column needs no encryption. `agentTokenIssuedAt` says when
//! the token was issued.
//!
//! `agentPanelUrl` and `agentIntervalSecs` are what the agent was installed
//! with, so an upgrade starts it again the same way. `agentLastPushAt` and
//! `agentVersion` are what the agent said in its last batch.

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
                    .add_column(ColumnDef::new(Alias::new("agentTokenHash")).text().null())
                    .add_column(
                        ColumnDef::new(Alias::new("agentTokenIssuedAt")).big_integer().null(),
                    )
                    .add_column(ColumnDef::new(Alias::new("agentPanelUrl")).text().null())
                    .add_column(
                        ColumnDef::new(Alias::new("agentIntervalSecs"))
                            .integer()
                            .not_null()
                            .default(10),
                    )
                    .add_column(ColumnDef::new(Alias::new("agentLastPushAt")).big_integer().null())
                    .add_column(ColumnDef::new(Alias::new("agentVersion")).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("agentVersion"))
                    .drop_column(Alias::new("agentLastPushAt"))
                    .drop_column(Alias::new("agentIntervalSecs"))
                    .drop_column(Alias::new("agentPanelUrl"))
                    .drop_column(Alias::new("agentTokenIssuedAt"))
                    .drop_column(Alias::new("agentTokenHash"))
                    .to_owned(),
            )
            .await
    }
}
