//! Creating a server at a cloud provider (CLD-001, CLD-002, CLD-006,
//! CLD-007, P11.S07).
//!
//! `cloud_provider_token` holds the token that reaches an account at a cloud
//! provider, stored `enc:`-encrypted, and `cloud_init_script` a script a new
//! server runs as it starts, stored the same way.
//!
//! On `server`, `cloudProvider` names the provider that made the server and
//! is `NULL` for a server added by its address; `cloudProviderTokenId` is the
//! token it is reached through; `cloudProviderServerId` is its id there, once
//! the provider said which it made; `cloudRegion`, `cloudSize` and
//! `cloudImage` are what it was asked as; `cloudInitScriptId` is the script it
//! was made with; `cloudProvisionStatus` and `cloudProvisionError` say whether
//! Oxploy finished making it a server of its own, and why not;
//! `cloudStatus` and `cloudStatusCheckedAt` keep what the provider last said
//! of it.
//!
//! `cloudProvisionFailed` on `notification` is the flag of the event a
//! channel is told of when making a server at a provider fails. It is off by
//! default, as for every event after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"job_kind\" ADD VALUE IF NOT EXISTS 'cloud_provision'")
            .await?;

        let token = Alias::new("cloud_provider_token");
        let token_id = Alias::new("cloudProviderTokenId");
        manager
            .create_table(
                Table::create()
                    .table(token.clone())
                    .col(ColumnDef::new(token_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("name")).text().not_null())
                    .col(ColumnDef::new(Alias::new("provider")).text().not_null())
                    .col(ColumnDef::new(Alias::new("token")).text().not_null())
                    .col(ColumnDef::new(Alias::new("organizationId")).text().not_null())
                    .col(ColumnDef::new(Alias::new("createdAt")).text().not_null())
                    .col(ColumnDef::new(Alias::new("validatedAt")).text().null())
                    .primary_key(Index::create().col(token_id.clone()))
                    .to_owned(),
            )
            .await?;

        let script = Alias::new("cloud_init_script");
        let script_id = Alias::new("cloudInitScriptId");
        manager
            .create_table(
                Table::create()
                    .table(script.clone())
                    .col(ColumnDef::new(script_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("organizationId")).text().not_null())
                    .col(ColumnDef::new(Alias::new("name")).text().not_null())
                    .col(ColumnDef::new(Alias::new("script")).text().not_null())
                    .col(ColumnDef::new(Alias::new("createdAt")).text().not_null())
                    .primary_key(Index::create().col(script_id.clone()))
                    .to_owned(),
            )
            .await?;

        let server_token = Alias::new("cloudProviderTokenId");
        let server_script = Alias::new("cloudInitScriptId");
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(ColumnDef::new(Server::CloudProvider).text().null())
                    .add_column(ColumnDef::new(server_token.clone()).text().null())
                    .add_column(ColumnDef::new(Server::CloudProviderServerId).text().null())
                    .add_column(ColumnDef::new(Server::CloudRegion).text().null())
                    .add_column(ColumnDef::new(Server::CloudSize).text().null())
                    .add_column(ColumnDef::new(Server::CloudImage).text().null())
                    .add_column(ColumnDef::new(server_script.clone()).text().null())
                    .add_column(ColumnDef::new(Server::CloudProvisionStatus).text().null())
                    .add_column(ColumnDef::new(Server::CloudProvisionError).text().null())
                    .add_column(ColumnDef::new(Server::CloudStatus).text().null())
                    .add_column(ColumnDef::new(Server::CloudStatusCheckedAt).big_integer().null())
                    .to_owned(),
            )
            .await?;
        // A token is kept while a server was made through it, as that server
        // is deleted at the provider through the same token.
        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_server_cloud_provider_token")
                    .from(Server::Table, server_token)
                    .to(token, token_id)
                    .on_delete(ForeignKeyAction::Restrict)
                    .to_owned(),
            )
            .await?;
        // A script goes without touching the servers that were made with it.
        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_server_cloud_init_script")
                    .from(Server::Table, server_script)
                    .to(script, script_id)
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::CloudProvisionFailed)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .drop_column(Notification::CloudProvisionFailed)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_foreign_key(
                ForeignKey::drop()
                    .name("fk_server_cloud_init_script")
                    .table(Server::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_foreign_key(
                ForeignKey::drop()
                    .name("fk_server_cloud_provider_token")
                    .table(Server::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Server::CloudStatusCheckedAt)
                    .drop_column(Server::CloudStatus)
                    .drop_column(Server::CloudProvisionError)
                    .drop_column(Server::CloudProvisionStatus)
                    .drop_column(Server::CloudInitScriptId)
                    .drop_column(Server::CloudImage)
                    .drop_column(Server::CloudSize)
                    .drop_column(Server::CloudRegion)
                    .drop_column(Server::CloudProviderServerId)
                    .drop_column(Server::CloudProviderTokenId)
                    .drop_column(Server::CloudProvider)
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(Alias::new("cloud_init_script")).to_owned()).await?;
        manager
            .drop_table(Table::drop().table(Alias::new("cloud_provider_token")).to_owned())
            .await?;
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Server {
    Table,
    #[sea_orm(iden = "cloudProvider")]
    CloudProvider,
    #[sea_orm(iden = "cloudProviderTokenId")]
    CloudProviderTokenId,
    #[sea_orm(iden = "cloudProviderServerId")]
    CloudProviderServerId,
    #[sea_orm(iden = "cloudRegion")]
    CloudRegion,
    #[sea_orm(iden = "cloudSize")]
    CloudSize,
    #[sea_orm(iden = "cloudImage")]
    CloudImage,
    #[sea_orm(iden = "cloudInitScriptId")]
    CloudInitScriptId,
    #[sea_orm(iden = "cloudProvisionStatus")]
    CloudProvisionStatus,
    #[sea_orm(iden = "cloudProvisionError")]
    CloudProvisionError,
    #[sea_orm(iden = "cloudStatus")]
    CloudStatus,
    #[sea_orm(iden = "cloudStatusCheckedAt")]
    CloudStatusCheckedAt,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    #[sea_orm(iden = "cloudProvisionFailed")]
    CloudProvisionFailed,
}
