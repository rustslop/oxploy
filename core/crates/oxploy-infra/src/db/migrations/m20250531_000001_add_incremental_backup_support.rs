//! Add incremental backup support.
//!
//! Creates the `backup_strategy` enum and adds three columns to the `backup`
//! table:
//! - `backup_strategy` (enum: full, incremental) — defaults to 'full'
//! - `last_full_backup_s3_key` (text, nullable) — tracks the base full backup
//! - `incremental_max_chain` (integer, nullable) — max incrementals before forcing full

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 1. Create the backup_strategy enum
        manager
            .get_connection()
            .execute_unprepared("CREATE TYPE \"backup_strategy\" AS ENUM ('full', 'incremental')")
            .await?;

        // 2. Add backup_strategy column (default 'full')
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(
                        ColumnDef::new(Alias::new("backup_strategy"))
                            .custom(Alias::new("backup_strategy"))
                            .not_null()
                            .default("full"),
                    )
                    .to_owned(),
            )
            .await?;

        // 3. Add last_full_backup_s3_key column (nullable)
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(ColumnDef::new(Alias::new("last_full_backup_s3_key")).text())
                    .to_owned(),
            )
            .await?;

        // 4. Add incremental_max_chain column (nullable integer, default 6)
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(
                        ColumnDef::new(Alias::new("incremental_max_chain"))
                            .integer()
                            .default(6),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Remove columns
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .drop_column(Alias::new("incremental_max_chain"))
                    .drop_column(Alias::new("last_full_backup_s3_key"))
                    .drop_column(Alias::new("backup_strategy"))
                    .to_owned(),
            )
            .await?;

        // Drop the enum
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS \"backup_strategy\"")
            .await?;

        Ok(())
    }
}
