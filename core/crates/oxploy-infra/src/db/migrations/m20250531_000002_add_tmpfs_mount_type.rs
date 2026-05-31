//! Add `tmpfs` variant to the `mount_type` PostgreSQL enum.
//!
//! Maps to: Docker tmpfs mount support for ephemeral in-memory storage.

#![allow(clippy::doc_markdown)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TYPE \"mount_type\" ADD VALUE IF NOT EXISTS 'tmpfs'")
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL does not support removing enum values.
        // The `tmpfs` variant will remain in the database enum.
        Ok(())
    }
}
