//! The task history on the `job` table, and the `task_template` table
//! (JOB-017, JOB-018, P02.S08).
//!
//! The task history is the `job` table itself: every long action is a job,
//! and a job is listed whatever state it is in. This migration adds what the
//! history still lacks. Who started the job (`actor_type`, `actor_id`), what
//! it acts on in a form that holds no secret (`target`), how long workers
//! ran it (`duration_ms`, which the queue's transition function adds to) and
//! what its handler produced (`result`).
//!
//! A job that was queued before this migration has no actor: nothing recorded
//! one, so `actor_type` stays NULL rather than calling it `system`.
//!
//! `task_template` holds a saved task: a job kind and the id of the one thing
//! that kind acts on. Running it goes through the same enqueue as the manual
//! route of that kind.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"job_actor\" AS ENUM \
                 ('user', 'api_key', 'deploy_token', 'webhook', 'schedule', 'system')",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Job::Table)
                    .add_column(ColumnDef::new(Job::ActorType).custom(Alias::new("job_actor")))
                    .add_column(ColumnDef::new(Job::ActorId).text())
                    .add_column(ColumnDef::new(Job::Target).text())
                    .add_column(ColumnDef::new(Job::DurationMs).big_integer().not_null().default(0))
                    .add_column(ColumnDef::new(Job::Result).json_binary())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(TaskTemplate::Table)
                    .col(ColumnDef::new(TaskTemplate::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(TaskTemplate::Name).text().not_null())
                    .col(ColumnDef::new(TaskTemplate::Description).text())
                    .col(
                        ColumnDef::new(TaskTemplate::Kind)
                            .custom(Alias::new("job_kind"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(TaskTemplate::TargetId).text().not_null())
                    .col(ColumnDef::new(TaskTemplate::CreatedBy).text())
                    .col(
                        ColumnDef::new(TaskTemplate::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(TaskTemplate::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(TaskTemplate::Table).to_owned()).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Job::Table)
                    .drop_column(Job::Result)
                    .drop_column(Job::DurationMs)
                    .drop_column(Job::Target)
                    .drop_column(Job::ActorId)
                    .drop_column(Job::ActorType)
                    .to_owned(),
            )
            .await?;
        manager.get_connection().execute_unprepared("DROP TYPE \"job_actor\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Job {
    Table,
    ActorType,
    ActorId,
    Target,
    DurationMs,
    Result,
}

#[derive(DeriveIden)]
enum TaskTemplate {
    Table,
    Id,
    Name,
    Description,
    Kind,
    TargetId,
    CreatedBy,
    CreatedAt,
    UpdatedAt,
}
