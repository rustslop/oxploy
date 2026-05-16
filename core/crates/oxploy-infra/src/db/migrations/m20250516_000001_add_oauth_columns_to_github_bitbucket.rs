//! Add OAuth token columns to the `github` and `bitbucket` tables.
//!
//! Both tables receive `access_token`, `refresh_token`, and `redirect_uri`
//! columns so they can store OAuth credentials alongside their existing
//! authentication mechanisms (GitHub App / Bitbucket app password).

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── github: add OAuth token columns ─────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Github::Table)
                    .add_column(ColumnDef::new(Github::AccessToken).text().null())
                    .add_column(ColumnDef::new(Github::RefreshToken).text().null())
                    .add_column(ColumnDef::new(Github::RedirectUri).text().null())
                    .to_owned(),
            )
            .await?;

        // ── bitbucket: add OAuth columns ────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Bitbucket::Table)
                    .add_column(ColumnDef::new(Bitbucket::ClientId).text().null())
                    .add_column(ColumnDef::new(Bitbucket::ClientSecret).text().null())
                    .add_column(ColumnDef::new(Bitbucket::AccessToken).text().null())
                    .add_column(ColumnDef::new(Bitbucket::RefreshToken).text().null())
                    .add_column(ColumnDef::new(Bitbucket::RedirectUri).text().null())
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── github: drop OAuth token columns ─────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Github::Table)
                    .drop_column(Github::AccessToken)
                    .drop_column(Github::RefreshToken)
                    .drop_column(Github::RedirectUri)
                    .to_owned(),
            )
            .await?;

        // ── bitbucket: drop OAuth columns ───────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Bitbucket::Table)
                    .drop_column(Bitbucket::ClientId)
                    .drop_column(Bitbucket::ClientSecret)
                    .drop_column(Bitbucket::AccessToken)
                    .drop_column(Bitbucket::RefreshToken)
                    .drop_column(Bitbucket::RedirectUri)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Github {
    Table,
    AccessToken,
    RefreshToken,
    RedirectUri,
}

#[derive(DeriveIden)]
enum Bitbucket {
    Table,
    ClientId,
    ClientSecret,
    AccessToken,
    RefreshToken,
    RedirectUri,
}
