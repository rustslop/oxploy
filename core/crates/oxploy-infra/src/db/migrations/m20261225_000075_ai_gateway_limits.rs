//! AI gateway: exact spend, cache token counts and in-flight reservations.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "ALTER TABLE ai_gateway_key ADD COLUMN spent_micro_usd BIGINT NOT NULL DEFAULT 0",
            "UPDATE ai_gateway_key SET spent_micro_usd = spent_cents * 10000",
            "ALTER TABLE ai_gateway_usage ADD COLUMN cache_creation_tokens BIGINT NOT NULL DEFAULT 0",
            "ALTER TABLE ai_gateway_usage ADD COLUMN cache_read_tokens BIGINT NOT NULL DEFAULT 0",
            "ALTER TABLE ai_gateway_usage ADD COLUMN cost_micro_usd BIGINT NOT NULL DEFAULT 0",
            "UPDATE ai_gateway_usage SET cost_micro_usd = cost_cents * 10000",
            "ALTER TABLE ai_gateway_usage ADD COLUMN price_source TEXT NOT NULL DEFAULT 'flat'",
            "CREATE TABLE ai_gateway_request (\
             id TEXT PRIMARY KEY, \
             key_id TEXT NOT NULL REFERENCES ai_gateway_key(id) ON DELETE CASCADE, \
             reserved_micro_usd BIGINT NOT NULL, \
             created_at TIMESTAMPTZ NOT NULL)",
            "CREATE INDEX ai_gateway_request_key_created ON ai_gateway_request (key_id, created_at)",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "DROP TABLE IF EXISTS ai_gateway_request",
            "ALTER TABLE ai_gateway_usage DROP COLUMN IF EXISTS price_source",
            "ALTER TABLE ai_gateway_usage DROP COLUMN IF EXISTS cost_micro_usd",
            "ALTER TABLE ai_gateway_usage DROP COLUMN IF EXISTS cache_read_tokens",
            "ALTER TABLE ai_gateway_usage DROP COLUMN IF EXISTS cache_creation_tokens",
            "ALTER TABLE ai_gateway_key DROP COLUMN IF EXISTS spent_micro_usd",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
