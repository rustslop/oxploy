//! The `builder` table (P05.S14, BLD-022).
//!
//! One row is a builder: the machine a build runs on. `builder_type` says
//! whether it is a server Oxploy reaches over SSH or a cloud provider that
//! starts an instance for one run, and `config` holds what kind it is.
//! `credentials` holds the keys the provider is asked with, encrypted.
//!
//! `build.builderId` makes a build run on a builder, instead of on
//! `build.buildServerId`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("CREATE TYPE \"builder_type\" AS ENUM ('server', 'aws')").await?;
        manager
            .create_table(
                Table::create()
                    .table(Builder::Table)
                    .col(ColumnDef::new(Builder::BuilderId).text().not_null().primary_key())
                    .col(ColumnDef::new(Builder::Name).text().not_null().unique_key())
                    .col(ColumnDef::new(Builder::Description).text())
                    .col(
                        ColumnDef::new(Builder::BuilderType)
                            .custom(Alias::new("builder_type"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(Builder::Config).json_binary().not_null())
                    .col(ColumnDef::new(Builder::Credentials).text())
                    .col(
                        ColumnDef::new(Builder::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Builder::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Build::Table)
                    .add_column(ColumnDef::new(Build::BuilderId).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter().table(Build::Table).drop_column(Build::BuilderId).to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(Builder::Table).to_owned()).await?;
        let db = manager.get_connection();
        db.execute_unprepared("DROP TYPE \"builder_type\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Builder {
    Table,
    #[sea_orm(iden = "builderId")]
    BuilderId,
    Name,
    Description,
    #[sea_orm(iden = "builderType")]
    BuilderType,
    Config,
    Credentials,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "updatedAt")]
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Build {
    Table,
    #[sea_orm(iden = "builderId")]
    BuilderId,
}
