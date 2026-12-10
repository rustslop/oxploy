//! Add `database_import` to the `job_kind` Postgres enum (P07.S05, DBS-023).
//!
//! An import of a dump into a database is a job of its own kind: it waits in
//! `job` for a worker, is cancelled through the queue, and ends as failed when
//! its worker died, because an import that was cut short must not run again
//! over what it had already written. The enum value is added in a migration of
//! its own, as the header of `m20261124_000001_create_job_table` says, because
//! PostgreSQL allows the new value in the transaction a migration runs in but
//! not its use there.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'database_import'")
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}
