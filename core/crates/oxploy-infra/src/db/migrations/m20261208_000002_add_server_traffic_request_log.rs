//! The switch of the access log of Traefik on the host of the panel
//! (OBS-026; P12.S10).
//!
//! `POST /settings/requests/toggle` turns the access log of Traefik on for
//! its own sake, and `PUT /servers/{id}/traffic` turns the same log on to
//! count it. `server_traffic.request_log_on` says which is on, so that
//! turning analytics off takes the log out only where the switch does not
//! want it.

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
                        ColumnDef::new(Alias::new("request_log_on"))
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
                    .table(Alias::new("server_traffic"))
                    .drop_column(Alias::new("request_log_on"))
                    .to_owned(),
            )
            .await
    }
}
