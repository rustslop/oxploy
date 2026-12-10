//! Adds two deploy options to `compose` (P06.S01: CMP-012, CMP-013).
//!
//! `buildCommand` is a compose command of its own that runs before the stack
//! starts, the way `docker_compose_custom_build_command` does in Coolify.
//! `rawMode` deploys the compose file exactly as it was given: no domain
//! labels, no networks, no suffix.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Compose::Table)
                    .add_column(ColumnDef::new(Compose::BuildCommand).text().not_null().default(""))
                    .add_column(
                        ColumnDef::new(Compose::RawMode).boolean().not_null().default(false),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Compose::Table)
                    .drop_column(Compose::RawMode)
                    .drop_column(Compose::BuildCommand)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Compose {
    Table,
    #[sea_orm(iden = "buildCommand")]
    BuildCommand,
    #[sea_orm(iden = "rawMode")]
    RawMode,
}
