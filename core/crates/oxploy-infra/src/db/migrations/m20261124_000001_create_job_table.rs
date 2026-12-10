//! The `job` table: the queue of decision D-06 (P02.S01).
//!
//! Long work used to be a task the HTTP handler spawned, so a restart lost
//! it. From here a unit of long work is a row in `job`. A worker claims it
//! with `SELECT ... FOR UPDATE SKIP LOCKED`, refreshes `heartbeat_at` while
//! it runs, and moves it through `job_status` with the one transition
//! function in `oxploy-jobs/src/queue.rs`. Nothing else writes `status`.
//!
//! `job_status` and `job_kind` are Postgres enum types, like the rest of the
//! schema's closed sets. A new kind needs `ALTER TYPE "job_kind" ADD VALUE`
//! in a forward migration of its own. PostgreSQL 12 and later allow that
//! inside the transaction a migration runs in, but not using the new value
//! in the same transaction.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TYPE \"job_status\" AS ENUM \
             ('queued', 'running', 'cancel_requested', 'done', 'failed', 'cancelled', 'interrupted')",
        )
        .await?;
        db.execute_unprepared(
            "CREATE TYPE \"job_kind\" AS ENUM \
             ('deploy', 'compose_deploy', 'backup', 'restore', 'volume_restore', \
             'web_server_restore', 'cleanup')",
        )
        .await?;

        manager
            .create_table(
                Table::create()
                    .table(Job::Table)
                    .col(ColumnDef::new(Job::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(Job::Kind).custom(Alias::new("job_kind")).not_null())
                    .col(ColumnDef::new(Job::Payload).json_binary().not_null())
                    .col(ColumnDef::new(Job::ServerId).text())
                    .col(
                        ColumnDef::new(Job::Status)
                            .custom(Alias::new("job_status"))
                            .not_null()
                            .default("queued"),
                    )
                    .col(ColumnDef::new(Job::Attempt).integer().not_null().default(0))
                    .col(
                        ColumnDef::new(Job::RunAfter)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Job::LockedBy).text())
                    .col(ColumnDef::new(Job::HeartbeatAt).timestamp_with_time_zone())
                    .col(
                        ColumnDef::new(Job::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Job::StartedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(Job::FinishedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(Job::Error).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_job_status_run_after")
                    .table(Job::Table)
                    .col(Job::Status)
                    .col(Job::RunAfter)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Job::Table).to_owned()).await?;
        let db = manager.get_connection();
        db.execute_unprepared("DROP TYPE \"job_kind\"").await?;
        db.execute_unprepared("DROP TYPE \"job_status\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Job {
    Table,
    Id,
    Kind,
    Payload,
    ServerId,
    Status,
    Attempt,
    RunAfter,
    LockedBy,
    HeartbeatAt,
    CreatedAt,
    StartedAt,
    FinishedAt,
    Error,
}
