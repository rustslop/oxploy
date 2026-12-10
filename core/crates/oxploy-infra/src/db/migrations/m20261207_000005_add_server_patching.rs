//! Patching a server (SRV-010 to SRV-012, P11.S04).
//!
//! `server_update` and `server_reboot` in `job_kind` are the jobs that update
//! packages on a server and that reboot one, so that both wait in `job` for a
//! worker and what they did is kept in the task history. The enum values are
//! added as `m20261205_000011_add_proxy_upgrade_job_kind` adds its own,
//! because PostgreSQL allows the new value in the transaction a migration
//! runs in but not its use there.
//!
//! `patch_check_result`, `patch_check_error` and `patch_checked_at` on
//! `server` keep what the last check of the updates waiting found, so that
//! the daily check can tell a change from what it said the day before.
//!
//! `serverUpdatesPending` on `notification` is the flag of the event a channel
//! is told of when a server has updates waiting. It is off by default, as for
//! every event after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'server_update'")
            .await?;
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'server_reboot'")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(ColumnDef::new(Server::PatchCheckResult).json_binary().null())
                    .add_column(ColumnDef::new(Server::PatchCheckError).text().null())
                    .add_column(ColumnDef::new(Server::PatchCheckedAt).big_integer().null())
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::ServerUpdatesPending)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .drop_column(Notification::ServerUpdatesPending)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Server::PatchCheckedAt)
                    .drop_column(Server::PatchCheckError)
                    .drop_column(Server::PatchCheckResult)
                    .to_owned(),
            )
            .await?;
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
    PatchCheckResult,
    PatchCheckError,
    PatchCheckedAt,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    #[sea_orm(iden = "serverUpdatesPending")]
    ServerUpdatesPending,
}
