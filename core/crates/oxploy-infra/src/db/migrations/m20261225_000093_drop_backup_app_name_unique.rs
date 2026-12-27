//! One service can hold several backup schedules.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "ALTER TABLE backup DROP CONSTRAINT IF EXISTS backup_app_name_key",
            "CREATE INDEX IF NOT EXISTS backup_app_name_idx ON backup (app_name)",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX IF EXISTS backup_app_name_idx")
            .await?;
        Ok(())
    }
}
