//! The `compose_policy` table (P06.S07, CMP-021).
//!
//! One row is the compose policy of a project: which of privileged mode, host
//! networking and host mounts every compose deployed into the project is
//! refused for. A project with no row refuses nothing.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ComposePolicy::Table)
                    .col(ColumnDef::new(ComposePolicy::ProjectId).text().not_null().primary_key())
                    .col(
                        ColumnDef::new(ComposePolicy::RefusePrivileged)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ComposePolicy::RefuseHostNetwork)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ComposePolicy::RefuseHostMounts)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(ComposePolicy::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(ComposePolicy::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ComposePolicy {
    Table,
    ProjectId,
    RefusePrivileged,
    RefuseHostNetwork,
    RefuseHostMounts,
    UpdatedAt,
}
