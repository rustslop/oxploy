//! The `secret_manager_link` table: the link of an application or of a
//! compose to a vault provider (P15.S05, SEC-009).
//!
//! A resource has one link at most. The link names the provider and nothing
//! else: no secret and no setting is stored with it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(SecretManagerLink::Table)
                    .col(ColumnDef::new(SecretManagerLink::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(SecretManagerLink::ResourceType).text().not_null())
                    .col(ColumnDef::new(SecretManagerLink::ResourceId).text().not_null())
                    .col(ColumnDef::new(SecretManagerLink::VaultProviderId).text().not_null())
                    .col(ColumnDef::new(SecretManagerLink::OrganizationId).text().not_null())
                    .col(ColumnDef::new(SecretManagerLink::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(SecretManagerLink::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("secret_manager_link_resource_idx")
                    .table(SecretManagerLink::Table)
                    .col(SecretManagerLink::ResourceType)
                    .col(SecretManagerLink::ResourceId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("secret_manager_link_provider_idx")
                    .table(SecretManagerLink::Table)
                    .col(SecretManagerLink::VaultProviderId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(SecretManagerLink::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum SecretManagerLink {
    Table,
    Id,
    ResourceType,
    ResourceId,
    VaultProviderId,
    OrganizationId,
    CreatedAt,
    UpdatedAt,
}
