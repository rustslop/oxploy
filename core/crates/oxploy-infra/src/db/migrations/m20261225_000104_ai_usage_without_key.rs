//! AI usage of the panel's own calls, which no gateway key makes.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE ai_gateway_usage ALTER COLUMN key_id DROP NOT NULL")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DELETE FROM ai_gateway_usage WHERE key_id IS NULL").await?;
        db.execute_unprepared("ALTER TABLE ai_gateway_usage ALTER COLUMN key_id SET NOT NULL")
            .await?;
        Ok(())
    }
}
