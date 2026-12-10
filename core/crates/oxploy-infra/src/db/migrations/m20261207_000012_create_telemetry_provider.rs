//! Telemetry providers (OBS-018; P12.S05).
//!
//! `telemetry_provider` holds one row for each backend an organization sends
//! what its servers measure, and what their containers write, to: which
//! backend it is (`kind`), which signals (`signals`, as JSON), and its
//! settings (`settings`, as JSON) with each key `enc:`-encrypted under
//! `OXPLOY_DATA_KEY`, as the log drain of a server is, so the column needs no
//! encryption of its own. `telemetryProviderIds` on `server` names, as a JSON
//! array, the providers the collector of that server sends to.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(TelemetryProvider::Table)
                    .col(
                        ColumnDef::new(TelemetryProvider::TelemetryProviderId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(TelemetryProvider::OrganizationId).text().not_null())
                    .col(ColumnDef::new(TelemetryProvider::Name).text().not_null())
                    .col(ColumnDef::new(TelemetryProvider::Kind).text().not_null())
                    .col(ColumnDef::new(TelemetryProvider::Signals).json_binary().not_null())
                    .col(ColumnDef::new(TelemetryProvider::Settings).json_binary().not_null())
                    .col(
                        ColumnDef::new(TelemetryProvider::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(TelemetryProvider::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_telemetry_provider_organization")
                            .from(TelemetryProvider::Table, TelemetryProvider::OrganizationId)
                            .to(Alias::new("organization"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .add_column(
                        ColumnDef::new(Alias::new("telemetryProviderIds")).json_binary().null(),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("telemetryProviderIds"))
                    .to_owned(),
            )
            .await?;
        manager.drop_table(Table::drop().table(TelemetryProvider::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum TelemetryProvider {
    Table,
    #[sea_orm(iden = "telemetryProviderId")]
    TelemetryProviderId,
    #[sea_orm(iden = "organizationId")]
    OrganizationId,
    Name,
    Kind,
    Signals,
    Settings,
    Enabled,
    #[sea_orm(iden = "createdAt")]
    CreatedAt,
}
