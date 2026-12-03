//! Adds the Git clone options to `application` (P05.S05: SRC-008, SRC-009,
//! SRC-010): Git LFS, shallow clone and the commit a deploy is pinned to.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(
                        ColumnDef::new(Application::GitLfsEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    // On by default, as in Coolify (`is_git_shallow_clone_enabled`).
                    .add_column(
                        ColumnDef::new(Application::GitShallowCloneEnabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .add_column(ColumnDef::new(Application::GitCommitSha).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::GitCommitSha)
                    .drop_column(Application::GitShallowCloneEnabled)
                    .drop_column(Application::GitLfsEnabled)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    GitLfsEnabled,
    GitShallowCloneEnabled,
    GitCommitSha,
}
