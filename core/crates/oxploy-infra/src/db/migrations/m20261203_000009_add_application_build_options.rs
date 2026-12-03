//! Adds Coolify-parity build option columns to `application` and the
//! `dockerfile` inline-source variant to `source_type`
//! (P05.S03: SRC-005, BLD-011, BLD-013, BLD-014, BLD-015, BLD-016, BLD-017).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TYPE \"source_type\" ADD VALUE IF NOT EXISTS 'dockerfile'")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(ColumnDef::new(Application::DockerfileContent).text().null())
                    .add_column(ColumnDef::new(Application::InstallCommand).text().null())
                    .add_column(ColumnDef::new(Application::BuildCommand).text().null())
                    .add_column(ColumnDef::new(Application::StartCommand).text().null())
                    .add_column(ColumnDef::new(Application::StaticImage).text().null())
                    .add_column(ColumnDef::new(Application::CustomNginxConfiguration).text().null())
                    .add_column(
                        ColumnDef::new(Application::IncludeSourceCommitInBuild)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Application::InjectBuildArgsToDockerfile)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .add_column(
                        ColumnDef::new(Application::IsDebugEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // PostgreSQL cannot drop an enum value in place; migrations are
        // forward-only (D-16). Drop only the added columns here.
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::IsDebugEnabled)
                    .drop_column(Application::InjectBuildArgsToDockerfile)
                    .drop_column(Application::IncludeSourceCommitInBuild)
                    .drop_column(Application::CustomNginxConfiguration)
                    .drop_column(Application::StaticImage)
                    .drop_column(Application::StartCommand)
                    .drop_column(Application::BuildCommand)
                    .drop_column(Application::InstallCommand)
                    .drop_column(Application::DockerfileContent)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    DockerfileContent,
    InstallCommand,
    BuildCommand,
    StartCommand,
    StaticImage,
    CustomNginxConfiguration,
    IncludeSourceCommitInBuild,
    InjectBuildArgsToDockerfile,
    IsDebugEnabled,
}
