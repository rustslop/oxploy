//! The `schedule_execution` table: the history of the runs of a schedule
//! (OBS-022).
//!
//! One row is one run of the command of a schedule, as its cron fired for it:
//! whether it is running, ended without an error or failed; what it wrote, cut
//! at a limit; why it failed, where the panel knows; its exit code; and the
//! deployment whose log it writes, where it made one. The row is written when
//! the run starts and finished when the run ends, so a run the panel was
//! killed during is left saying it was running.
//!
//! The rows go with the schedule they belong to.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"schedule_execution_status\" AS ENUM ('running', 'success', 'failed')",
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ScheduleExecution::Table)
                    .col(
                        ColumnDef::new(ScheduleExecution::ScheduleExecutionId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ScheduleExecution::ScheduleId).text().not_null())
                    .col(ColumnDef::new(ScheduleExecution::DeploymentId).text())
                    .col(
                        ColumnDef::new(ScheduleExecution::Status)
                            .custom(Alias::new("schedule_execution_status"))
                            .not_null()
                            .default("running"),
                    )
                    .col(ColumnDef::new(ScheduleExecution::Output).text())
                    .col(ColumnDef::new(ScheduleExecution::Error).text())
                    .col(ColumnDef::new(ScheduleExecution::ExitCode).integer())
                    .col(
                        ColumnDef::new(ScheduleExecution::StartedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(ScheduleExecution::FinishedAt).timestamp_with_time_zone())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_schedule_execution_schedule")
                            .from(ScheduleExecution::Table, ScheduleExecution::ScheduleId)
                            .to(Alias::new("schedule"), Alias::new("scheduleId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_schedule_execution_schedule_started")
                    .table(ScheduleExecution::Table)
                    .col(ScheduleExecution::ScheduleId)
                    .col(ScheduleExecution::StartedAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(ScheduleExecution::Table).to_owned()).await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE \"schedule_execution_status\"")
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum ScheduleExecution {
    Table,
    #[sea_orm(iden = "scheduleExecutionId")]
    ScheduleExecutionId,
    #[sea_orm(iden = "scheduleId")]
    ScheduleId,
    #[sea_orm(iden = "deploymentId")]
    DeploymentId,
    Status,
    Output,
    Error,
    #[sea_orm(iden = "exitCode")]
    ExitCode,
    #[sea_orm(iden = "startedAt")]
    StartedAt,
    #[sea_orm(iden = "finishedAt")]
    FinishedAt,
}
