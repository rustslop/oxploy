//! Image update checks and their notification event (P05.S11).
//!
//! APP-020 and NTF-027.
//!
//! `application.image_update_mode` is what an application does when the tag
//! of its image points at a new digest: `off`, `notify` or `redeploy`.
//! `application.image_digest` is the digest the last check saw, so that one
//! new digest is told of once and not on every check. The new channels are
//! off by default for `notification.image_update_available`, as for every
//! event after the first ones.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(
                        ColumnDef::new(Application::ImageUpdateMode)
                            .text()
                            .not_null()
                            .default("off"),
                    )
                    .add_column(ColumnDef::new(Application::ImageDigest).text().null())
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Notification::Table)
                    .add_column(
                        ColumnDef::new(Notification::ImageUpdateAvailable)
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
                    .drop_column(Notification::ImageUpdateAvailable)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::ImageDigest)
                    .drop_column(Application::ImageUpdateMode)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    ImageUpdateMode,
    ImageDigest,
}

#[derive(DeriveIden)]
enum Notification {
    Table,
    ImageUpdateAvailable,
}
