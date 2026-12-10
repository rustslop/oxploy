//! Paused status (RUN-036, P04.S09).
//!
//! Adds `paused` to `application_status`, the enum every resource status
//! column uses, for a resource paused on the standalone runtime.

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TYPE \"application_status\" ADD VALUE IF NOT EXISTS 'paused'",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL cannot drop an enum value in place; migrations are
        // forward-only (D-16).
        Ok(())
    }
}
