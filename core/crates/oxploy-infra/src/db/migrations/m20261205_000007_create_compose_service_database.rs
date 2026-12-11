//! The `compose_service_database` table (P06.S05, TPL-008), and the column of
//! `backup` that names one of its rows.
//!
//! One row is a database service that a compose file declares, found by its
//! image, with the user, the password and the database its environment names.
//! `backup.serviceDatabaseId` names the row a scheduled backup dumps, as
//! `postgresId` names a managed database. As the tables around them, neither
//! carries a foreign key: a compose that is deleted removes its rows itself.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ComposeServiceDatabase::Table)
                    .col(
                        ColumnDef::new(ComposeServiceDatabase::ServiceDatabaseId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ComposeServiceDatabase::ComposeId).text().not_null())
                    .col(ColumnDef::new(ComposeServiceDatabase::ServiceName).text().not_null())
                    .col(ColumnDef::new(ComposeServiceDatabase::Engine).text().not_null())
                    .col(ColumnDef::new(ComposeServiceDatabase::Image).text().not_null())
                    .col(ColumnDef::new(ComposeServiceDatabase::DatabaseName).text())
                    .col(ColumnDef::new(ComposeServiceDatabase::DatabaseUser).text())
                    .col(ColumnDef::new(ComposeServiceDatabase::DatabasePassword).text())
                    .col(
                        ColumnDef::new(ComposeServiceDatabase::CreatedAt)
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
                    .name("idx_compose_service_database_service")
                    .table(ComposeServiceDatabase::Table)
                    .unique()
                    .col(ComposeServiceDatabase::ComposeId)
                    .col(ComposeServiceDatabase::ServiceName)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(ColumnDef::new(Alias::new("serviceDatabaseId")).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .drop_column(Alias::new("serviceDatabaseId"))
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(ComposeServiceDatabase::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ComposeServiceDatabase {
    Table,
    #[sea_orm(iden = "serviceDatabaseId")]
    ServiceDatabaseId,
    #[sea_orm(iden = "composeId")]
    ComposeId,
    #[sea_orm(iden = "serviceName")]
    ServiceName,
    Engine,
    Image,
    #[sea_orm(iden = "databaseName")]
    DatabaseName,
    #[sea_orm(iden = "databaseUser")]
    DatabaseUser,
    #[sea_orm(iden = "databasePassword")]
    DatabasePassword,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
}
