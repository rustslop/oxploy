//! The `cron_entry` table: what the scheduler remembers about each cron it
//! registers, so that a run missed while the server was off is found at the
//! next boot (JOB-015, P02.S07).
//!
//! One row per registration, keyed by the scheduler's own key (a `schedule`
//! id, `backup:{backup_id}` or `cleanup:{server_id}`). It holds when the entry
//! was registered and when its cron last fired. Nothing before this migration
//! is remembered, so the first boot after it replays nothing: an entry that
//! has no row counts as registered at that boot.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(CronEntry::Table)
                    .col(ColumnDef::new(CronEntry::Key).text().not_null().primary_key())
                    .col(
                        ColumnDef::new(CronEntry::FirstRegisteredAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(CronEntry::LastFiredAt).timestamp_with_time_zone())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(CronEntry::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum CronEntry {
    Table,
    Key,
    FirstRegisteredAt,
    LastFiredAt,
}
