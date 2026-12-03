//! The `service_dependency` table (P05.S12, APP-022).
//!
//! One row is an edge: `service` depends on `depends_on`, both services of
//! the same project. A deploy of `depends_on` queues `service` once
//! `depends_on` is healthy. The edge names its services by kind and id
//! rather than by a foreign key, because a service is one of eight tables.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ServiceDependency::Table)
                    .col(
                        ColumnDef::new(ServiceDependency::DependencyId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ServiceDependency::ProjectId).text().not_null())
                    .col(ColumnDef::new(ServiceDependency::ServiceType).text().not_null())
                    .col(ColumnDef::new(ServiceDependency::ServiceId).text().not_null())
                    .col(ColumnDef::new(ServiceDependency::DependsOnType).text().not_null())
                    .col(ColumnDef::new(ServiceDependency::DependsOnId).text().not_null())
                    .col(
                        ColumnDef::new(ServiceDependency::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_service_dependency_edge")
                    .table(ServiceDependency::Table)
                    .unique()
                    .col(ServiceDependency::ServiceType)
                    .col(ServiceDependency::ServiceId)
                    .col(ServiceDependency::DependsOnType)
                    .col(ServiceDependency::DependsOnId)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_service_dependency_project")
                    .table(ServiceDependency::Table)
                    .col(ServiceDependency::ProjectId)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_service_dependency_depends_on")
                    .table(ServiceDependency::Table)
                    .col(ServiceDependency::DependsOnType)
                    .col(ServiceDependency::DependsOnId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ServiceDependency::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum ServiceDependency {
    Table,
    DependencyId,
    ProjectId,
    ServiceType,
    ServiceId,
    DependsOnType,
    DependsOnId,
    CreatedAt,
}
