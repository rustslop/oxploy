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
                    .table(CloudBuilderInstance::Table)
                    .col(
                        ColumnDef::new(CloudBuilderInstance::LeaseId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(CloudBuilderInstance::JobId).text().not_null())
                    .col(ColumnDef::new(CloudBuilderInstance::Attempt).integer().not_null())
                    .col(ColumnDef::new(CloudBuilderInstance::BuilderId).text().not_null())
                    .col(ColumnDef::new(CloudBuilderInstance::BuilderName).text().not_null())
                    .col(ColumnDef::new(CloudBuilderInstance::Region).text().not_null())
                    .col(ColumnDef::new(CloudBuilderInstance::CloudInstanceId).text())
                    .col(ColumnDef::new(CloudBuilderInstance::Address).text())
                    .col(
                        ColumnDef::new(CloudBuilderInstance::Status)
                            .custom(Alias::new("cloud_instance_status"))
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(CloudBuilderInstance::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(CloudBuilderInstance::TerminatedAt)
                            .timestamp_with_time_zone(),
                    )
                    .col(ColumnDef::new(CloudBuilderInstance::Error).text())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_cloud_builder_instance_status")
                    .table(CloudBuilderInstance::Table)
                    .col(CloudBuilderInstance::Status)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_cloud_builder_instance_builder")
                    .table(CloudBuilderInstance::Table)
                    .col(CloudBuilderInstance::BuilderId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(CloudBuilderInstance::Table).to_owned()).await?;
        let db = manager.get_connection();
        db.execute_unprepared("DROP TYPE \"cloud_instance_status\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum CloudBuilderInstance {
    Table,
    #[sea_orm(iden = "leaseId")]
    LeaseId,
    #[sea_orm(iden = "jobId")]
    JobId,
    Attempt,
    #[sea_orm(iden = "builderId")]
    BuilderId,
    #[sea_orm(iden = "builderName")]
    BuilderName,
    Region,
    #[sea_orm(iden = "cloudInstanceId")]
    CloudInstanceId,
    Address,
    Status,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "terminatedAt")]
    TerminatedAt,
    Error,
}
