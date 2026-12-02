//! Adds `application.cancel_superseded`: which older deployments of an
//! application a new one cancels (JOB-008, P02.S05).
//!
//! A Postgres enum type, like the rest of the schema's closed sets, with the
//! values `never`, `queued_only` and `queued_and_running`. It defaults to
//! `never`, so that upgrading changes no deployment's behaviour: a default
//! that cancels running work would take deployments by surprise.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"cancel_superseded\" AS ENUM \
                 ('never', 'queued_only', 'queued_and_running')",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(
                        ColumnDef::new(Application::CancelSuperseded)
                            .custom(Alias::new("cancel_superseded"))
                            .not_null()
                            .default("never"),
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
                    .drop_column(Application::CancelSuperseded)
                    .to_owned(),
            )
            .await?;
        manager.get_connection().execute_unprepared("DROP TYPE \"cancel_superseded\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    CancelSuperseded,
}
