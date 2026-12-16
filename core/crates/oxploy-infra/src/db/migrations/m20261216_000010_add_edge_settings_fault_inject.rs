//! Fault-injection knob on `edge_settings` (P25.S01, EDG-001).
//!
//! A controllable test/ops setting that makes the forward-auth hook
//! behave as if the rule service failed, so the fail-open/fail-closed
//! path can be proven end to end. `NULL`/empty means no injection.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(EdgeSettings::Table)
                    .add_column(ColumnDef::new(EdgeSettings::FaultInject).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(EdgeSettings::Table)
                    .drop_column(EdgeSettings::FaultInject)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum EdgeSettings {
    Table,
    FaultInject,
}
