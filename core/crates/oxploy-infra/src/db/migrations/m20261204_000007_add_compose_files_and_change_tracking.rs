//! Adds the compose workflow options of P06.S06 to `compose`.
//!
//! `composeFiles` is the ordered list of compose files that are applied after
//! the compose file (CMP-017). `onlyIfChanged` makes a deploy start nothing
//! when no service changed since the last one (CMP-018), and
//! `serviceHashes` holds the hash of every service that the last deploy
//! started, which is what the next one is compared with.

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
                    .add_column(ColumnDef::new(Compose::ComposeFiles).json_binary().default("[]"))
                    .add_column(
                        ColumnDef::new(Compose::OnlyIfChanged).boolean().not_null().default(false),
                    )
                    .add_column(ColumnDef::new(Compose::ServiceHashes).json_binary())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Compose::Table)
                    .drop_column(Compose::ServiceHashes)
                    .drop_column(Compose::OnlyIfChanged)
                    .drop_column(Compose::ComposeFiles)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Compose {
    Table,
    #[sea_orm(iden = "composeFiles")]
    ComposeFiles,
    #[sea_orm(iden = "onlyIfChanged")]
    OnlyIfChanged,
    #[sea_orm(iden = "serviceHashes")]
    ServiceHashes,
}
