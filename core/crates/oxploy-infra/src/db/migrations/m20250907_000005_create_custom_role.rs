//! Creates the `custom_role` table (custom organization roles with granular
//! permissions), matching the `custom_role` entity in
//! `oxploy-infra/src/db/entities/custom_role.rs`.

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(CustomRole::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(CustomRole::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(CustomRole::OrganizationId).text().not_null())
                    .col(ColumnDef::new(CustomRole::Name).text().not_null())
                    .col(ColumnDef::new(CustomRole::Description).text())
                    .col(ColumnDef::new(CustomRole::Permissions).json().not_null())
                    .col(
                        ColumnDef::new(CustomRole::CreatedAt)
                            .timestamp()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(CustomRole::UpdatedAt).timestamp())
                    .foreign_key(
                        ForeignKey::create()
                            .from(CustomRole::Table, CustomRole::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(CustomRole::Table).to_owned()).await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum CustomRole {
    Table,
    Id,
    OrganizationId,
    Name,
    Description,
    Permissions,
    CreatedAt,
    UpdatedAt,
}

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}
