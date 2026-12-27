//! An uptime monitor's failure threshold and a cron monitor's alarm severity.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE uptime_monitor ADD COLUMN failure_threshold INTEGER NOT NULL DEFAULT 1",
        )
        .await?;
        db.execute_unprepared(
            "ALTER TABLE cron_monitor ADD COLUMN severity TEXT NOT NULL DEFAULT 'warning'",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE uptime_monitor DROP COLUMN IF EXISTS failure_threshold")
            .await?;
        db.execute_unprepared("ALTER TABLE cron_monitor DROP COLUMN IF EXISTS severity").await?;
        Ok(())
    }
}
