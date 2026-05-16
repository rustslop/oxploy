//! Create the `custom_role` table for organization-level RBAC.

#![allow(missing_docs)]

use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{json, text, text_null, timestamp_with_time_zone, timestamp_with_time_zone_null};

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
                    .col(text(CustomRole::Id).primary_key())
                    .col(text(CustomRole::OrganizationId).not_null())
                    .col(text(CustomRole::Name).not_null())
                    .col(text_null(CustomRole::Description))
                    .col(json(CustomRole::Permissions).not_null())
                    .col(
                        timestamp_with_time_zone(CustomRole::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(timestamp_with_time_zone_null(CustomRole::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(CustomRole::Table, CustomRole::OrganizationId)
                            .to(Alias::new("organization"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(CustomRole::Table).to_owned())
            .await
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
