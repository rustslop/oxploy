//! Adds HTTP and command health check columns to `application` (RUN-021,
//! P04.S03).
//!
//! Disabled by default (`health_check_enabled = false`) so existing
//! applications keep their current deploy behavior until health checks are
//! explicitly enabled.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TYPE \"health_check_type\" AS ENUM ('http', 'cmd')")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(
                        ColumnDef::new(Application::HealthCheckEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckType)
                            .custom(Alias::new("health_check_type"))
                            .not_null()
                            .default("http"),
                    )
                    .add_column(ColumnDef::new(Application::HealthCheckCommand).text().null())
                    .add_column(
                        ColumnDef::new(Application::HealthCheckMethod)
                            .text()
                            .not_null()
                            .default("GET"),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckScheme)
                            .text()
                            .not_null()
                            .default("http"),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckHost)
                            .text()
                            .not_null()
                            .default("localhost"),
                    )
                    .add_column(ColumnDef::new(Application::HealthCheckPort).integer().null())
                    .add_column(
                        ColumnDef::new(Application::HealthCheckPath)
                            .text()
                            .not_null()
                            .default("/"),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckReturnCode)
                            .integer()
                            .not_null()
                            .default(200),
                    )
                    .add_column(ColumnDef::new(Application::HealthCheckResponseText).text().null())
                    .add_column(
                        ColumnDef::new(Application::HealthCheckInterval)
                            .integer()
                            .not_null()
                            .default(5),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckTimeout)
                            .integer()
                            .not_null()
                            .default(5),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckRetries)
                            .integer()
                            .not_null()
                            .default(10),
                    )
                    .add_column(
                        ColumnDef::new(Application::HealthCheckStartPeriod)
                            .integer()
                            .not_null()
                            .default(5),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::HealthCheckStartPeriod)
                    .drop_column(Application::HealthCheckRetries)
                    .drop_column(Application::HealthCheckTimeout)
                    .drop_column(Application::HealthCheckInterval)
                    .drop_column(Application::HealthCheckResponseText)
                    .drop_column(Application::HealthCheckReturnCode)
                    .drop_column(Application::HealthCheckPath)
                    .drop_column(Application::HealthCheckPort)
                    .drop_column(Application::HealthCheckHost)
                    .drop_column(Application::HealthCheckScheme)
                    .drop_column(Application::HealthCheckMethod)
                    .drop_column(Application::HealthCheckCommand)
                    .drop_column(Application::HealthCheckType)
                    .drop_column(Application::HealthCheckEnabled)
                    .to_owned(),
            )
            .await?;

        manager
            .get_connection()
            .execute_unprepared("DROP TYPE \"health_check_type\"")
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    HealthCheckEnabled,
    HealthCheckType,
    HealthCheckCommand,
    HealthCheckMethod,
    HealthCheckScheme,
    HealthCheckHost,
    HealthCheckPort,
    HealthCheckPath,
    HealthCheckReturnCode,
    HealthCheckResponseText,
    HealthCheckInterval,
    HealthCheckTimeout,
    HealthCheckRetries,
    HealthCheckStartPeriod,
}
