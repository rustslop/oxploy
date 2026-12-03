//! Adds the `application_server` join table, the servers an application
//! deploys to besides the one its `serverId` names (RUN-025, P04.S07), and
//! `deployment.parentDeploymentId`, which groups the deployment of each
//! server under one deployment.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let application_server = Alias::new("application_server");
        let application_id = Alias::new("applicationId");
        let server_id = Alias::new("serverId");
        manager
            .create_table(
                Table::create()
                    .table(application_server.clone())
                    .col(ColumnDef::new(application_id.clone()).text().not_null())
                    .col(ColumnDef::new(server_id.clone()).text().not_null())
                    .col(ColumnDef::new(Alias::new("networkId")).text())
                    .col(ColumnDef::new(Alias::new("createdAt")).text().not_null())
                    .primary_key(Index::create().col(application_id.clone()).col(server_id.clone()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_application_server_application")
                            .from(application_server.clone(), application_id.clone())
                            .to(Alias::new("application"), application_id.clone())
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_application_server_server")
                            .from(application_server.clone(), server_id.clone())
                            .to(Alias::new("server"), server_id.clone())
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_application_server_network")
                            .from(application_server.clone(), Alias::new("networkId"))
                            .to(Alias::new("network"), Alias::new("networkId"))
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("deployment"))
                    .add_column(ColumnDef::new(Alias::new("parentDeploymentId")).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_deployment_parent_deployment_id")
                    .table(Alias::new("deployment"))
                    .col(Alias::new("parentDeploymentId"))
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_deployment_parent_deployment_id")
                    .table(Alias::new("deployment"))
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("deployment"))
                    .drop_column(Alias::new("parentDeploymentId"))
                    .to_owned(),
            )
            .await?;

        manager
            .drop_table(Table::drop().table(Alias::new("application_server")).to_owned())
            .await?;

        Ok(())
    }
}
