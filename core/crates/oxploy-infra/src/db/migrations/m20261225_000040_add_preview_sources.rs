use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE mount ADD COLUMN share_with_previews BOOLEAN NOT NULL DEFAULT FALSE",
        )
        .await?;
        db.execute_unprepared("ALTER TABLE preview_deployment ADD COLUMN docker_tag TEXT").await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TABLE mount DROP COLUMN IF EXISTS share_with_previews")
            .await?;
        db.execute_unprepared("ALTER TABLE preview_deployment DROP COLUMN IF EXISTS docker_tag")
            .await?;
        Ok(())
    }
}
