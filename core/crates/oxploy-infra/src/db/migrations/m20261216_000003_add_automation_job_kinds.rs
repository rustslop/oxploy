//! Add the automation job kinds to the `job_kind` Postgres enum (P20):
//! `automation_procedure`, `automation_action`, `automation_repo`, `automation_sync`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for kind in
            ["automation_procedure", "automation_action", "automation_repo", "automation_sync"]
        {
            manager
                .get_connection()
                .execute_unprepared(&format!(
                    "ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS '{kind}'"
                ))
                .await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}
