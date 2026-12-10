//! The `build` table (P05.S13, BLD-019, BLD-020, BLD-021).
//!
//! One row is a build as its own resource: what a run builds (`config`,
//! which holds the source and the builder), how the result is tagged, for
//! which platforms, and to which registry it is pushed. The version columns
//! are the last version a run took; `latest_*` say which version a
//! deployment that follows the build deploys, and are set when a run ends
//! well.
//!
//! `application.buildId` makes an application follow a build: its deploys
//! take the build's newest version and build nothing.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Build::Table)
                    .col(ColumnDef::new(Build::BuildId).text().not_null().primary_key())
                    .col(ColumnDef::new(Build::Name).text().not_null().unique_key())
                    .col(ColumnDef::new(Build::Description).text())
                    .col(ColumnDef::new(Build::EnvironmentId).text().not_null())
                    .col(ColumnDef::new(Build::BuildServerId).text())
                    .col(ColumnDef::new(Build::RegistryId).text())
                    .col(ColumnDef::new(Build::ImageName).text())
                    .col(ColumnDef::new(Build::Config).json_binary().not_null())
                    .col(ColumnDef::new(Build::ImageTag).text())
                    .col(
                        ColumnDef::new(Build::IncludeVersionTags)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(ColumnDef::new(Build::IncludeLatestTag).boolean().not_null().default(true))
                    .col(ColumnDef::new(Build::IncludeCommitTag).boolean().not_null().default(true))
                    .col(ColumnDef::new(Build::VersionMajor).big_integer().not_null().default(0))
                    .col(ColumnDef::new(Build::VersionMinor).big_integer().not_null().default(0))
                    .col(ColumnDef::new(Build::VersionPatch).big_integer().not_null().default(0))
                    .col(ColumnDef::new(Build::AutoIncrement).boolean().not_null().default(true))
                    .col(ColumnDef::new(Build::Platforms).json_binary())
                    .col(ColumnDef::new(Build::LatestVersion).text())
                    .col(ColumnDef::new(Build::LatestImage).text())
                    .col(ColumnDef::new(Build::LatestCommit).text())
                    .col(
                        ColumnDef::new(Build::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Build::UpdatedAt)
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
                    .name("idx_build_environment")
                    .table(Build::Table)
                    .col(Build::EnvironmentId)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(ColumnDef::new(Application::BuildId).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::BuildId)
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(Build::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum Build {
    Table,
    #[sea_orm(iden = "buildId")]
    BuildId,
    Name,
    Description,
    #[sea_orm(iden = "environmentId")]
    EnvironmentId,
    #[sea_orm(iden = "buildServerId")]
    BuildServerId,
    #[sea_orm(iden = "registryId")]
    RegistryId,
    #[sea_orm(iden = "imageName")]
    ImageName,
    Config,
    #[sea_orm(iden = "imageTag")]
    ImageTag,
    #[sea_orm(iden = "includeVersionTags")]
    IncludeVersionTags,
    #[sea_orm(iden = "includeLatestTag")]
    IncludeLatestTag,
    #[sea_orm(iden = "includeCommitTag")]
    IncludeCommitTag,
    #[sea_orm(iden = "versionMajor")]
    VersionMajor,
    #[sea_orm(iden = "versionMinor")]
    VersionMinor,
    #[sea_orm(iden = "versionPatch")]
    VersionPatch,
    #[sea_orm(iden = "autoIncrement")]
    AutoIncrement,
    Platforms,
    #[sea_orm(iden = "latestVersion")]
    LatestVersion,
    #[sea_orm(iden = "latestImage")]
    LatestImage,
    #[sea_orm(iden = "latestCommit")]
    LatestCommit,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "updatedAt")]
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Application {
    Table,
    #[sea_orm(iden = "buildId")]
    BuildId,
}
