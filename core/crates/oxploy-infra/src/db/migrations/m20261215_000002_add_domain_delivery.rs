//! Delivery columns on `domain` (P25.S04, EDG-007/EDG-008):
//! `delivery_profile` (`direct` default, `tunnel`, `connector`), the
//! connector kind for the last, and its upstream URL for a custom
//! connector. Nullable-free defaults keep every existing domain on the
//! direct profile it already has.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Domain::Table)
                    .add_column(
                        ColumnDef::new(Domain::DeliveryProfile)
                            .text()
                            .not_null()
                            .default("direct"),
                    )
                    .add_column(ColumnDef::new(Domain::DeliveryConnector).text())
                    .add_column(ColumnDef::new(Domain::DeliveryUpstream).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Domain::Table)
                    .drop_column(Domain::DeliveryProfile)
                    .drop_column(Domain::DeliveryConnector)
                    .drop_column(Domain::DeliveryUpstream)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Domain {
    Table,
    DeliveryProfile,
    DeliveryConnector,
    DeliveryUpstream,
}