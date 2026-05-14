//! Add `updated_at` columns to tables that were missing them.
//!
//! The original Dokploy schema stores `updatedAt` on most entities but the
//! initial Oxploy migration only created `created_at`.  This migration adds
//! the missing column and back-fills it with the current `created_at` value.

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tables = [
            "application",
            "compose",
            "notification",
            "server",
            "schedule",
            "project",
        ];

        for table in tables {
            // Skip if table doesn't exist yet (may not have been created by earlier migrations)
            if !manager.has_table(table).await.unwrap_or(false) {
                continue;
            }

            // Only add the column if it doesn't already exist.
            if manager
                .has_column(table, "updatedAt")
                .await
                .unwrap_or(false)
            {
                continue;
            }

            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(table))
                        .add_column_if_not_exists(
                            ColumnDef::new(Alias::new("updatedAt"))
                                .text()
                                .not_null()
                                .default("1970-01-01T00:00:00.000Z"),
                        )
                        .to_owned(),
                )
                .await?;

            // Back-fill existing rows: set updatedAt = createdAt.
            // Only attempt if the table has a createdAt column.
            if manager
                .has_column(table, "createdAt")
                .await
                .unwrap_or(false)
            {
                let sql = format!(
                    "UPDATE \"{table}\" SET \"updatedAt\" = \"createdAt\" WHERE \"updatedAt\" = '1970-01-01T00:00:00.000Z'"
                );
                manager
                    .get_connection()
                    .execute_unprepared(&sql)
                    .await?;
            }
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tables = [
            "application",
            "compose",
            "notification",
            "server",
            "schedule",
            "project",
        ];

        for table in tables {
            if manager
                .has_column(table, "updatedAt")
                .await
                .unwrap_or(false)
            {
                manager
                    .alter_table(
                        Table::alter()
                            .table(Alias::new(table))
                            .drop_column(Alias::new("updatedAt"))
                            .to_owned(),
                    )
                    .await?;
            }
        }

        Ok(())
    }
}
