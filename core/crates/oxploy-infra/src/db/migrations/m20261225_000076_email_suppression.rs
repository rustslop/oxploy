//! Email suppression lists, seen SNS deliveries and the SNS topic of a project.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "CREATE TABLE email_suppression (\
             id TEXT PRIMARY KEY, \
             organization_id TEXT NOT NULL, \
             email TEXT NOT NULL, \
             reason TEXT NOT NULL, \
             detail TEXT NOT NULL, \
             created_at TIMESTAMPTZ NOT NULL)",
            "CREATE UNIQUE INDEX email_suppression_org_email \
             ON email_suppression (organization_id, email)",
            "CREATE TABLE email_sns_receipt (\
             message_id TEXT PRIMARY KEY, \
             received_at TIMESTAMPTZ NOT NULL)",
            "ALTER TABLE app_service_settings ADD COLUMN ses_sns_topic_arn TEXT NOT NULL DEFAULT ''",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "ALTER TABLE app_service_settings DROP COLUMN IF EXISTS ses_sns_topic_arn",
            "DROP TABLE IF EXISTS email_sns_receipt",
            "DROP TABLE IF EXISTS email_suppression",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
