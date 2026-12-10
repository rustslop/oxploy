//! Adds `deployment_queue_limit` to `server` and `web_server_settings`, and
//! indexes `job (server_id, status)` for per-server concurrency and queue-depth
//! checks (JOB-004, JOB-005, P02.S02).
//!
//! Coolify `deployment_queue_limit` parity: limits how many build jobs may wait
//! in `queued` per server before `enqueue` refuses new work with HTTP 429.
//! Defaults to 25 on both tables; per-server overrides the global default.

use sea_orm_migration::prelude::*;

/// Default maximum number of queued deployments per server.
const DEFAULT_DEPLOYMENT_QUEUE_LIMIT: i32 = 25;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("deployment_queue_limit"))
                            .integer()
                            .not_null()
                            .default(DEFAULT_DEPLOYMENT_QUEUE_LIMIT),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("deployment_queue_limit"))
                            .integer()
                            .not_null()
                            .default(DEFAULT_DEPLOYMENT_QUEUE_LIMIT),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_job_server_id_status")
                    .table(Job::Table)
                    .col(Job::ServerId)
                    .col(Job::Status)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().name("idx_job_server_id_status").table(Job::Table).to_owned())
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Alias::new("deployment_queue_limit"))
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(Alias::new("deployment_queue_limit"))
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}

#[derive(DeriveIden)]
enum Job {
    Table,
    ServerId,
    Status,
}
