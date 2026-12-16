//! The `observability_alarm` flag of a notification (APM-015, P23.S06):
//! whether a channel is told when an application-observability alarm
//! fires or resolves. Off until a channel turns it on, like the other
//! per-event flags.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("notification"))
                    .add_column(
                        ColumnDef::new(Alias::new("observability_alarm"))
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
                    .table(Alias::new("notification"))
                    .drop_column(Alias::new("observability_alarm"))
                    .to_owned(),
            )
            .await
    }
}
