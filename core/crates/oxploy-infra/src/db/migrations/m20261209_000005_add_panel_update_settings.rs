//! Adds the update settings of the panel to `web_server_settings`
//! (PLT-004, BAK-018, P16.S04).
//!
//! Coolify `is_auto_update_enabled`, `auto_update_frequency` and
//! `is_backup_before_update_enabled` parity:
//!
//! - `is_auto_update_enabled`: the scheduler may start an update on its own;
//! - `auto_update_window`: the local clock window it may start one in,
//!   `HH:MM-HH:MM`; `NULL` is `04:00-05:00`;
//! - `is_backup_before_update_enabled`: the database is dumped before the
//!   update, and a failed update puts the dump back. Off by choice only: with
//!   it off a failed update goes back to the previous image and nothing else.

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
                        ColumnDef::new(WebServerSettings::IsAutoUpdateEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(ColumnDef::new(WebServerSettings::AutoUpdateWindow).text())
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::IsBackupBeforeUpdateEnabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [
            WebServerSettings::IsBackupBeforeUpdateEnabled,
            WebServerSettings::AutoUpdateWindow,
            WebServerSettings::IsAutoUpdateEnabled,
        ] {
            manager
                .alter_table(
                    Table::alter().table(WebServerSettings::Table).drop_column(column).to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    IsAutoUpdateEnabled,
    AutoUpdateWindow,
    IsBackupBeforeUpdateEnabled,
}
