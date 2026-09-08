//! Adds `web_server_settings.traefik_dashboard` — the persisted Traefik
//! dashboard toggle (POST /settings/toggle-dashboard previously restarted the
//! container without persisting anything).
//!
//! No upstream drizzle counterpart: oxploy-specific column for the settings
//! page toggle, following the same shape as the 0167/0168/0172 drift columns
//! in m20250907_000003. Fresh-DB-only precedent applies (no deployed DBs).

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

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
                    .add_column(
                        ColumnDef::new(Alias::new("traefik_dashboard"))
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(Alias::new("traefik_dashboard"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}
