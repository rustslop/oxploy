//! The `cloud_builder_instance` table (P05.S14, BLD-022).
//!
//! One row is a cloud instance a builder started for one run of a build.
//! A run writes the row, as `starting`, before it asks the provider for the
//! instance, so that the instance is known to the panel whatever happens
//! next. A run that ends asks the provider to terminate the instance and
//! writes `terminated`; what is not `terminated` when the panel starts, or
//! when the worker of its run is found gone, is asked to terminate again.
//!
//! `builder_type` is created by `m20261204_000003_create_builder`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TYPE \"cloud_instance_status\" AS ENUM ('starting', 'up', 'terminating', \
             'terminated')",
        )
        .await?;
        manager
            .create_table(
                Table::create()
                    .table(Instance::Table)
                    .col(ColumnDef::new(Instance::LeaseId).text().not_null().primary_key())
                    .col(ColumnDef::new(Instance::JobId).text().not_null())
                    .col(ColumnDef::new(Instance::Attempt).integer().not_null())
                    .col(ColumnDef::new(Instance::BuilderId).text().not_null())
                    .col(ColumnDef::new(Instance::BuilderName).text().not_null())
                    .col(ColumnDef::new(Instance::Region).text().not_null())
                    .col(ColumnDef::new(Instance::CloudInstanceId).text())
                    .col(ColumnDef::new(Instance::Address).text())
                    .col(
                        ColumnDef::new(Instance::Status)
                            .custom(Alias::new("cloud_instance_status"))
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Instance::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Instance::TerminatedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(Instance::Error).text())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_cloud_builder_instance_status")
                    .table(Instance::Table)
                    .col(Instance::Status)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_cloud_builder_instance_builder")
                    .table(Instance::Table)
                    .col(Instance::BuilderId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Instance::Table).to_owned()).await?;
        let db = manager.get_connection();
        db.execute_unprepared("DROP TYPE \"cloud_instance_status\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Instance {
    Table,
    LeaseId,
    JobId,
    Attempt,
    BuilderId,
    BuilderName,
    Region,
    CloudInstanceId,
    Address,
    Status,
    CreatedAt,
    TerminatedAt,
    Error,
}
