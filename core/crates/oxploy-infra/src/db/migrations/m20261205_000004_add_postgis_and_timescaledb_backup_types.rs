//! Add `postgis` and `timescaledb` to the `database_type` Postgres enum (P07.S06, DBS-029).
//!
//! A backup of a PostGIS or TimescaleDB database keeps its row in `engine_database`, linked
//! through `engineDatabaseId` as a ClickHouse or SQLite backup is, and names its engine by this
//! enum. As the header of `m20261124_000001_create_job_table` says, PostgreSQL allows a new enum
//! value in the transaction a migration runs in but not its use there, so nothing here uses them.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"database_type\" ADD VALUE IF NOT EXISTS 'postgis'")
            .await?;
        db.execute_unprepared("ALTER TYPE \"database_type\" ADD VALUE IF NOT EXISTS 'timescaledb'")
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}
