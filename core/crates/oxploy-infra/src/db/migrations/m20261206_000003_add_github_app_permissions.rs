//! What GitHub says a GitHub App may do (P10.S02, GIT-016): five nullable
//! text columns on `github`. A periodic job reads the permissions and the
//! events of each App from GitHub and writes them here, with the permissions
//! Oxploy needs that the App lacks, when that reading was last taken, and why
//! the last one failed when it did.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let table = Github::Table;
        manager
            .alter_table(
                Table::alter()
                    .table(table)
                    .add_column(ColumnDef::new(Github::GithubAppPermissions).text().null())
                    .add_column(ColumnDef::new(Github::GithubAppEvents).text().null())
                    .add_column(ColumnDef::new(Github::GithubMissingPermissions).text().null())
                    .add_column(ColumnDef::new(Github::GithubPermissionsSyncedAt).text().null())
                    .add_column(ColumnDef::new(Github::GithubPermissionsSyncError).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Github::Table)
                    .drop_column(Github::GithubAppPermissions)
                    .drop_column(Github::GithubAppEvents)
                    .drop_column(Github::GithubMissingPermissions)
                    .drop_column(Github::GithubPermissionsSyncedAt)
                    .drop_column(Github::GithubPermissionsSyncError)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Github {
    Table,
    #[sea_orm(iden = "githubAppPermissions")]
    GithubAppPermissions,
    #[sea_orm(iden = "githubAppEvents")]
    GithubAppEvents,
    #[sea_orm(iden = "githubMissingPermissions")]
    GithubMissingPermissions,
    #[sea_orm(iden = "githubPermissionsSyncedAt")]
    GithubPermissionsSyncedAt,
    #[sea_orm(iden = "githubPermissionsSyncError")]
    GithubPermissionsSyncError,
}
