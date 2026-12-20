//! Link an app service email config to a DNS provider (P24/SVC-001).
//!
//! When set, Oxploy can auto-create DKIM TXT records through the P09 DNS
//! provider integration for the configured email domain.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE app_service_settings ADD COLUMN email_dns_provider_id TEXT",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TABLE app_service_settings DROP COLUMN IF EXISTS email_dns_provider_id",
        )
        .await?;
        Ok(())
    }
}
