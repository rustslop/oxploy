//! Proxy operations (P09.S02).
//!
//! PRX-011: an upgrade of the proxy image is a job of its own kind, so that
//! it waits in `job` for a worker and is cancelled through the queue. The
//! enum value is added in a migration of its own, as the header of
//! `m20261124_000001_create_job_table` says, because PostgreSQL allows the
//! new value in the transaction a migration runs in but not its use there.
//!
//! The same step adds the event a channel can be told of when the proxy of a
//! server runs an older version than the recommended one. The flag is off by
//! default, as for every event after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'proxy_upgrade'")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::ProxyOutdated)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    ProxyOutdated,
}
