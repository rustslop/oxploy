//! Adds `rollback_retention_count` to `web_server_settings`: how many rollback
//! snapshots are kept per application before older ones are pruned (APP-008,
//! P05.S07). Defaults to 10.

use sea_orm_migration::prelude::*;

/// Default number of rollback snapshots kept per application.
const DEFAULT_ROLLBACK_RETENTION_COUNT: i32 = 10;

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
                        ColumnDef::new(Alias::new("rollback_retention_count"))
                            .integer()
                            .not_null()
                            .default(DEFAULT_ROLLBACK_RETENTION_COUNT),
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
                    .drop_column(Alias::new("rollback_retention_count"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}
