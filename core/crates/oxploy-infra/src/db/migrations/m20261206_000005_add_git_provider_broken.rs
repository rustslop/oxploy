//! The broken mark of a git provider (P10.S03, GIT-011 and GIT-013): two
//! nullable text columns on `git_provider`. A GitLab or Gitea account whose
//! expired token the host would not renew marks its provider broken, with
//! why in `brokenReason` and when in `brokenAt` (RFC 3339). A token the host
//! does give, or an authorization made again, takes the mark off.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(GitProvider::Table)
                    .add_column(ColumnDef::new(GitProvider::BrokenReason).text().null())
                    .add_column(ColumnDef::new(GitProvider::BrokenAt).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(GitProvider::Table)
                    .drop_column(GitProvider::BrokenReason)
                    .drop_column(GitProvider::BrokenAt)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum GitProvider {
    Table,
    #[sea_orm(iden = "brokenReason")]
    BrokenReason,
    #[sea_orm(iden = "brokenAt")]
    BrokenAt,
}
