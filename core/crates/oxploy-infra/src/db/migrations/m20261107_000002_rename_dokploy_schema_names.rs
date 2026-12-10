//! Renames the dokploy-era schema identifiers to their oxploy names.
//!
//! P00.S04 renamed `ScheduleType::DokployServer` to `LocalServer`
//! (`local-server`), `dokploy_restart`/`dokploy_backup` to
//! `server_restart`/`server_backup`, and `detachDokployNetwork` to
//! `detachDefaultNetwork` in the entities. Doing the same inside the already
//! dated migrations that created those names was wrong: sea-orm records
//! applied migrations by name only (`seaql_migrations` keeps `version` +
//! `applied_at`, no checksum), so every database that had already run them —
//! anything created from `master` — kept the old names while the entities
//! moved to the new ones, and no migration would ever reconcile the two.
//! Migrations are append-only (docs/engineering.md rule 10), so the rename
//! ships here, as the forward migration the plan asked for.
//!
//! `ALTER TYPE ... RENAME VALUE` (PostgreSQL 10+) relabels the value in
//! place, and existing rows follow automatically because enum columns store
//! the `pg_enum` entry, not the label text.
//!
//! Databases created from the broken in-place rewrite (never released; no
//! installed base before 1.0, decisions D-15) already carry the new names and
//! are re-created, not migrated.

#![allow(clippy::doc_markdown)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Tables carrying the `detachDokployNetwork` column
/// (m20250907_000001_add_network_tables).
const DETACH_TABLES: &[&str] =
    &["application", "libsql", "mariadb", "mongo", "mysql", "postgres", "redis"];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            "ALTER TYPE \"schedule_type\" RENAME VALUE 'dokploy-server' TO 'local-server'",
        )
        .await?;

        for (from, to) in
            [("dokploy_restart", "server_restart"), ("dokploy_backup", "server_backup")]
        {
            db.execute_unprepared(&format!(
                "ALTER TABLE \"notification\" RENAME COLUMN \"{from}\" TO \"{to}\""
            ))
            .await?;
        }

        for table in DETACH_TABLES {
            db.execute_unprepared(&format!(
                "ALTER TABLE \"{table}\" RENAME COLUMN \"detachDokployNetwork\" \
                 TO \"detachDefaultNetwork\""
            ))
            .await?;
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            "ALTER TYPE \"schedule_type\" RENAME VALUE 'local-server' TO 'dokploy-server'",
        )
        .await?;

        for (from, to) in
            [("server_restart", "dokploy_restart"), ("server_backup", "dokploy_backup")]
        {
            db.execute_unprepared(&format!(
                "ALTER TABLE \"notification\" RENAME COLUMN \"{from}\" TO \"{to}\""
            ))
            .await?;
        }

        for table in DETACH_TABLES {
            db.execute_unprepared(&format!(
                "ALTER TABLE \"{table}\" RENAME COLUMN \"detachDefaultNetwork\" \
                 TO \"detachDokployNetwork\""
            ))
            .await?;
        }

        Ok(())
    }
}
