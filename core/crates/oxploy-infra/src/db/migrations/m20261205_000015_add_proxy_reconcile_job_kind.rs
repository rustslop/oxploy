//! Proxy resilience (P09.S11).
//!
//! PRX-020: a reconcile of a server's routes is a job of its own kind, so
//! that it waits in `job` for a worker and what it did is kept in the task
//! history. The enum value is added as
//! `m20261205_000011_add_proxy_upgrade_job_kind` adds its own, because
//! PostgreSQL allows the new value in the transaction a migration runs in but
//! not its use there.
//!
//! PRX-019: the same step adds the event a channel is told of when the proxy
//! of a server stops answering. The flag is off by default, as for every
//! event after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'proxy_reconcile'")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::ProxyDown).boolean().not_null().default(false),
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
    ProxyDown,
}
