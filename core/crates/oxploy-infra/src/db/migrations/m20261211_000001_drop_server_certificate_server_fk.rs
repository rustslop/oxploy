//! The CA of the local host has no `server` row to hang on (P07.S03).
//!
//! `server_certificate.server_id` pointed at `server` with a cascading foreign key, which
//! fits a remote server's CA and nothing else: a database with TLS on the local host takes
//! its certificate from a CA kept under the id `local`, and the local host is in no row of
//! `server` for that CA to point at. The key goes, so the CA of the local host can be kept
//! like any other; a remote server's certificates are still found by their `server_id`, and
//! the rows of a server are removed with it by the code that deletes servers.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE \"server_certificate\" DROP CONSTRAINT \"fk_server_certificate_server\"",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE \"server_certificate\" ADD CONSTRAINT \
                 \"fk_server_certificate_server\" FOREIGN KEY (\"server_id\") REFERENCES \
                 \"server\" (\"serverId\") ON DELETE CASCADE",
            )
            .await?;
        Ok(())
    }
}
