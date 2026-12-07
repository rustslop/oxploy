//! The health monitor of an application (OBS-023): its policy, what the
//! panel remembers of it, and the result of every check.
//!
//! `application_health_monitor` has one row for each application the monitor
//! watches: after how many checks failed in a row it is restarted, how many
//! times that is done while it keeps failing, how often it is checked, and
//! what the panel counted so far, which lives here and not in its memory so
//! that a panel started again does not forget the restarts it already made.
//!
//! `application_health_result` has one row for each check. A row says whether
//! the application answered, how long it took, why it did not, and whether
//! that check made the monitor restart it. The newest rows are kept per
//! application by `oxploy_jobs::app_health`.
//!
//! `appUnhealthy` on `notification` is the flag of the event a channel is
//! told of when the monitor restarts an application, and when it stops
//! restarting one at the limit. It is off by default, as for every event
//! after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ApplicationHealthMonitor::Table)
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::ApplicationId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::FailureThreshold)
                            .integer()
                            .not_null()
                            .default(3),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::MaxRestarts)
                            .integer()
                            .not_null()
                            .default(3),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::IntervalSecs)
                            .integer()
                            .not_null()
                            .default(60),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::ConsecutiveFailures)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::Restarts)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::LimitReached)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ApplicationHealthMonitor::LastStatus).text())
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::LastCheckedAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::LastRestartedAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(ApplicationHealthMonitor::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_application_health_monitor_application")
                            .from(
                                ApplicationHealthMonitor::Table,
                                ApplicationHealthMonitor::ApplicationId,
                            )
                            .to(Alias::new("application"), Alias::new("applicationId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ApplicationHealthResult::Table)
                    .col(
                        ColumnDef::new(ApplicationHealthResult::HealthResultId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ApplicationHealthResult::ApplicationId).text().not_null())
                    .col(ColumnDef::new(ApplicationHealthResult::ServerId).text())
                    .col(ColumnDef::new(ApplicationHealthResult::Status).text().not_null())
                    .col(
                        ColumnDef::new(ApplicationHealthResult::DurationMs)
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(ApplicationHealthResult::ExitCode).integer())
                    .col(ColumnDef::new(ApplicationHealthResult::Reason).text())
                    .col(
                        ColumnDef::new(ApplicationHealthResult::Restarted)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ApplicationHealthResult::RestartError).text())
                    .col(
                        ColumnDef::new(ApplicationHealthResult::CheckedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_application_health_result_application")
                            .from(
                                ApplicationHealthResult::Table,
                                ApplicationHealthResult::ApplicationId,
                            )
                            .to(Alias::new("application"), Alias::new("applicationId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_application_health_result_application_checked")
                    .table(ApplicationHealthResult::Table)
                    .col(ApplicationHealthResult::ApplicationId)
                    .col(ApplicationHealthResult::CheckedAt)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::AppUnhealthy)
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
                    .drop_column(Notification::AppUnhealthy)
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(ApplicationHealthResult::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ApplicationHealthMonitor::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ApplicationHealthMonitor {
    Table,
    #[sea_orm(iden = "application_id")]
    ApplicationId,
    #[sea_orm(iden = "failure_threshold")]
    FailureThreshold,
    #[sea_orm(iden = "max_restarts")]
    MaxRestarts,
    #[sea_orm(iden = "interval_secs")]
    IntervalSecs,
    #[sea_orm(iden = "consecutive_failures")]
    ConsecutiveFailures,
    #[sea_orm(iden = "restarts")]
    Restarts,
    #[sea_orm(iden = "limit_reached")]
    LimitReached,
    #[sea_orm(iden = "last_status")]
    LastStatus,
    #[sea_orm(iden = "last_checked_at")]
    LastCheckedAt,
    #[sea_orm(iden = "last_restarted_at")]
    LastRestartedAt,
    #[sea_orm(iden = "created_at")]
    CreatedAt,
    #[sea_orm(iden = "updated_at")]
    UpdatedAt,
}

#[derive(DeriveIden)]
enum ApplicationHealthResult {
    Table,
    #[sea_orm(iden = "health_result_id")]
    HealthResultId,
    #[sea_orm(iden = "application_id")]
    ApplicationId,
    #[sea_orm(iden = "server_id")]
    ServerId,
    #[sea_orm(iden = "status")]
    Status,
    #[sea_orm(iden = "duration_ms")]
    DurationMs,
    #[sea_orm(iden = "exit_code")]
    ExitCode,
    #[sea_orm(iden = "reason")]
    Reason,
    #[sea_orm(iden = "restarted")]
    Restarted,
    #[sea_orm(iden = "restart_error")]
    RestartError,
    #[sea_orm(iden = "checked_at")]
    CheckedAt,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    #[sea_orm(iden = "appUnhealthy")]
    AppUnhealthy,
}
