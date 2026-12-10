//! Domain options (P09.S12).
//!
//! DOM-018: `is_primary` on `domain`. At most one domain of an application
//! is primary, which the API keeps true by clearing the others; every other
//! domain of it sends its requests there. `false` for every row that exists.
//!
//! DOM-015, DOM-017: `panel_domains` on the `web_server_settings` row: every
//! address the proxy routes to the panel, its own domain first and the
//! addresses it was reached at before after it. NULL where none was saved,
//! which leaves the panel at its domain, as before, or at the nip.io name of
//! the server's address.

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
                    .add_column(
                        ColumnDef::new(Domain::IsPrimary).boolean().not_null().default(false),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(ColumnDef::new(WebServerSettings::PanelDomains).json().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::PanelDomains)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter().table(Domain::Table).drop_column(Domain::IsPrimary).to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Domain {
    Table,
    IsPrimary,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    PanelDomains,
}
