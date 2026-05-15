//! Add is_revoked and last_active_at columns to the session table.
//!
//! These fields enable proper session validation: revocation checking
//! and rolling refresh of session activity timestamps.

#![allow(clippy::doc_markdown)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Session::Table)
                    .add_column(
                        ColumnDef::new(Session::IsRevoked).boolean().not_null().default(false),
                    )
                    .add_column(ColumnDef::new(Session::LastActiveAt).timestamp())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Session::Table)
                    .drop_column(Session::IsRevoked)
                    .drop_column(Session::LastActiveAt)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Session {
    Table,
    IsRevoked,
    LastActiveAt,
}
