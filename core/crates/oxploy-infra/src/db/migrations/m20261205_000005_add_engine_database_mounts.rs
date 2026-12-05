//! A mount for a database whose row is in `engine_database` (P07.S08, DBS-035).
//!
//! `service_type` gains `engine_database`, and a mount of that type names its database in
//! `engineDatabaseId`. The row says which engine it is, so the one value serves every engine the
//! table holds. As the header of `m20261124_000001_create_job_table` says, PostgreSQL allows a new
//! enum value in the transaction a migration runs in but not its use there, so nothing here uses it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("mount"))
                    .add_column(ColumnDef::new(Alias::new("engineDatabaseId")).text())
                    .to_owned(),
            )
            .await?;
        let db = manager.get_connection();
        db.execute_unprepared(
            "ALTER TYPE \"service_type\" ADD VALUE IF NOT EXISTS 'engine_database'",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("mount"))
                    .drop_column(Alias::new("engineDatabaseId"))
                    .to_owned(),
            )
            .await?;
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}
