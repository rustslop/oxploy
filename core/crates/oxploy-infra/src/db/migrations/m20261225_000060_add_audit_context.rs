use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"ALTER TABLE audit_log ADD COLUMN outcome TEXT, ADD COLUMN status_code INTEGER, ADD COLUMN ip_address TEXT, ADD COLUMN user_agent TEXT, ADD COLUMN auth_method TEXT, ADD COLUMN api_key_id TEXT, ADD COLUMN api_key_name TEXT, ADD COLUMN impersonator_id TEXT, ADD COLUMN changes JSONB, ADD COLUMN sign_in BOOLEAN NOT NULL DEFAULT FALSE"#,
        )
        .await?;
        db.execute_unprepared(r#"CREATE INDEX idx_audit_log_created_at ON audit_log (created_at)"#)
            .await?;
        db.execute_unprepared(
            r#"CREATE INDEX idx_audit_log_sign_in ON audit_log ("userId", ip_address) WHERE sign_in"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(r#"DROP INDEX IF EXISTS idx_audit_log_sign_in"#).await?;
        db.execute_unprepared(r#"DROP INDEX IF EXISTS idx_audit_log_created_at"#).await?;
        db.execute_unprepared(
            r#"ALTER TABLE audit_log DROP COLUMN IF EXISTS outcome, DROP COLUMN IF EXISTS status_code, DROP COLUMN IF EXISTS ip_address, DROP COLUMN IF EXISTS user_agent, DROP COLUMN IF EXISTS auth_method, DROP COLUMN IF EXISTS api_key_id, DROP COLUMN IF EXISTS api_key_name, DROP COLUMN IF EXISTS impersonator_id, DROP COLUMN IF EXISTS changes, DROP COLUMN IF EXISTS sign_in"#,
        )
        .await?;
        Ok(())
    }
}
