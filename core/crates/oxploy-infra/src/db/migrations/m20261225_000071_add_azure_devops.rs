use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TABLE azure_devops (\
             \"azureDevopsId\" TEXT PRIMARY KEY, \
             organization_url TEXT NOT NULL, \
             token TEXT, \
             webhook_secret TEXT, \
             git_provider_id TEXT NOT NULL REFERENCES git_provider(\"gitProviderId\") ON DELETE CASCADE)",
        )
        .await?;
        for table in ["application", "compose"] {
            db.execute_unprepared(&format!(
                "ALTER TABLE {table} \
                 ADD COLUMN azure_project TEXT, \
                 ADD COLUMN azure_repository TEXT, \
                 ADD COLUMN azure_branch TEXT, \
                 ADD COLUMN \"azureDevopsId\" TEXT \
                 REFERENCES azure_devops(\"azureDevopsId\") ON DELETE SET NULL"
            ))
            .await?;
        }
        db.execute_unprepared(
            "ALTER TABLE application \
             ADD COLUMN azure_build_path TEXT, \
             ADD COLUMN \"manualWebhookSecretAzure\" TEXT",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE application \
             DROP COLUMN IF EXISTS azure_build_path, \
             DROP COLUMN IF EXISTS \"manualWebhookSecretAzure\"",
        )
        .await?;
        for table in ["application", "compose"] {
            db.execute_unprepared(&format!(
                "ALTER TABLE {table} \
                 DROP COLUMN IF EXISTS azure_project, \
                 DROP COLUMN IF EXISTS azure_repository, \
                 DROP COLUMN IF EXISTS azure_branch, \
                 DROP COLUMN IF EXISTS \"azureDevopsId\""
            ))
            .await?;
        }
        db.execute_unprepared("DROP TABLE IF EXISTS azure_devops").await?;
        Ok(())
    }
}
