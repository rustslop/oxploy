//! Adds `max_upload_size_mb` to `web_server_settings`: the largest archive an
//! application upload accepts, in MiB (SRC-006, P05.S04). Defaults to 500.

use sea_orm_migration::prelude::*;

/// Default largest archive one upload may hold, in MiB.
const DEFAULT_MAX_UPLOAD_SIZE_MB: i32 = 500;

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
                        ColumnDef::new(Alias::new("max_upload_size_mb"))
                            .integer()
                            .not_null()
                            .default(DEFAULT_MAX_UPLOAD_SIZE_MB),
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
                    .drop_column(Alias::new("max_upload_size_mb"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}
