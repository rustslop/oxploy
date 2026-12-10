//! The `volume_backup_hold` table: what a run of a volume backup stopped and
//! has not started again (P08.S08, BAK-028).
//!
//! One row is one run, the `job` that archives the volume. The run writes the
//! row before it stops a container or scales a Swarm service to zero, and
//! changes it as each is started again. A worker that dies mid-copy leaves the
//! row behind, and the sweeper of `oxploy-jobs/src/recovery.rs` reads it to
//! start again what the run stopped, on the server the row names.
//!
//! It has no foreign key: a run that is gone, or was let go of, is one no
//! worker holds, and its row is what brings its containers back.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(VolumeBackupHold::Table)
                    .col(ColumnDef::new(VolumeBackupHold::JobId).text().not_null().primary_key())
                    .col(ColumnDef::new(VolumeBackupHold::ServerId).text())
                    .col(ColumnDef::new(VolumeBackupHold::Stopped).json().not_null())
                    .col(
                        ColumnDef::new(VolumeBackupHold::HeldAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(VolumeBackupHold::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum VolumeBackupHold {
    Table,
    JobId,
    ServerId,
    Stopped,
    HeldAt,
}
