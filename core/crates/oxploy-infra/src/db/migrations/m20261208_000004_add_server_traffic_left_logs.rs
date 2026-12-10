//! The logs a switch of proxy leaves behind (OBS-032; P12.S16).
//!
//! An hour of the access log is counted once it has closed, so at a switch
//! the lines the proxy a server leaves wrote to the hour of the switch were
//! not counted yet when the offset of the server moved to the log of the new
//! proxy. `server_traffic.left_logs` is a JSON array that keeps, in the order
//! of the switches, for each of them the proxy that wrote the log, how many
//! bytes of it were counted before the switch, and the hour of the switch.
//! The collector reads each once more when its hour has closed and writes
//! what it counted, before it takes it out.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server_traffic"))
                    .add_column(
                        ColumnDef::new(Alias::new("left_logs"))
                            .json_binary()
                            .not_null()
                            .default("[]"),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server_traffic"))
                    .drop_column(Alias::new("left_logs"))
                    .to_owned(),
            )
            .await
    }
}
