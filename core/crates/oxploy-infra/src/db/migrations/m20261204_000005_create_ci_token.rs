//! The `ci_token` table (P05.S15, BLD-026).
//!
//! One row is a CI token: the credential an external CI uses to register an
//! already-built image against one application, and nothing else. The
//! application is a foreign key, so deleting the application deletes its
//! tokens. What is stored is the SHA-256 of the token, never the token: it
//! is answered once, when it is made.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(CiToken::Table)
                    .col(ColumnDef::new(CiToken::CiTokenId).text().not_null().primary_key())
                    .col(ColumnDef::new(CiToken::ApplicationId).text().not_null())
                    .col(ColumnDef::new(CiToken::Name).text().not_null())
                    .col(ColumnDef::new(CiToken::TokenHash).text().not_null().unique_key())
                    .col(ColumnDef::new(CiToken::Prefix).text().not_null())
                    .col(ColumnDef::new(CiToken::CreatedBy).text())
                    .col(
                        ColumnDef::new(CiToken::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(CiToken::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(CiToken::LastUsedAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(CiToken::ExpiresAt).timestamp_with_time_zone())
                    .col(ColumnDef::new(CiToken::RevokedAt).timestamp_with_time_zone())
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_ci_token_application")
                            .from(CiToken::Table, CiToken::ApplicationId)
                            .to(Alias::new("application"), Alias::new("applicationId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_ci_token_application")
                    .table(CiToken::Table)
                    .col(CiToken::ApplicationId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(CiToken::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum CiToken {
    Table,
    #[sea_orm(iden = "ciTokenId")]
    CiTokenId,
    #[sea_orm(iden = "applicationId")]
    ApplicationId,
    Name,
    #[sea_orm(iden = "tokenHash")]
    TokenHash,
    Prefix,
    #[sea_orm(iden = "createdBy")]
    CreatedBy,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
    #[sea_orm(iden = "updatedAt")]
    UpdatedAt,
    #[sea_orm(iden = "lastUsedAt")]
    LastUsedAt,
    #[sea_orm(iden = "expiresAt")]
    ExpiresAt,
    #[sea_orm(iden = "revokedAt")]
    RevokedAt,
}
