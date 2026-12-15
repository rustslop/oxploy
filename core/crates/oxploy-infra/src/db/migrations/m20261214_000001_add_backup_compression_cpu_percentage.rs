//! `backup.compressionCpuPercentage`: how much CPU a backup's dump
//! compression may use (P08.S03, BAK-017).
//!
//! `1` to `99` bounds the dump program in its container with cpulimit
//! where the image carries it, else nice; `NULL` (and the run's own
//! reading of `0`/`100`) leaves it unbounded. A nullable integer, so
//! backups made before this column keep their unbounded behaviour.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(ColumnDef::new(Alias::new("compressionCpuPercentage")).integer())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .drop_column(Alias::new("compressionCpuPercentage"))
                    .to_owned(),
            )
            .await
    }
}
