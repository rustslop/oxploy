//! Environment-level access tiers on `member` (P14.S01, IAM-031).
//!
//! Adds a nullable JSONB map (`environment_access_tiers`) keyed by
//! `environment_id` with values `"read"`, `"deploy"`, `"write"`, or `"admin"`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Member::Table)
                    .add_column(ColumnDef::new(Member::EnvironmentAccessTiers).json_binary())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Member::Table)
                    .drop_column(Member::EnvironmentAccessTiers)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Member {
    Table,
    EnvironmentAccessTiers,
}
