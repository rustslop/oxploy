//! `logCleanupCron` had a default nobody chose and nothing read. Now that the
//! schedule empties the access log, it is off until it is saved.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE web_server_settings ALTER COLUMN log_cleanup_cron DROP DEFAULT",
        )
        .await?;
        db.execute_unprepared(
            "UPDATE web_server_settings SET log_cleanup_cron = NULL \
             WHERE log_cleanup_cron = '0 0 * * *'",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE web_server_settings ALTER COLUMN log_cleanup_cron \
                 SET DEFAULT '0 0 * * *'",
            )
            .await?;
        Ok(())
    }
}
