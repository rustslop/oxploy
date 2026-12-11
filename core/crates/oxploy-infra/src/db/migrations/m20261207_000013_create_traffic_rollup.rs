//! The rows of traffic analytics and the settings of a server for it
//! (OBS-019).
//!
//! `server_traffic` holds, per server, whether the access log of its proxy
//! is counted, how a client address is kept (`hashed`, `full` or `off`), and
//! how far into that log the panel has read. `traffic_rollup` holds what was
//! counted: one row per server, resource, bucket (an hour or a day),
//! dimension (`total`, `host`, `path`, `country` or `visitor`) and value.
//!
//! A server is its id, and `local` for the host the panel runs on, which has
//! no row of `server`: that is why neither table refers to `server`. The rows
//! of a server that was removed go when retention prunes, or sooner.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ServerTraffic::Table)
                    .col(ColumnDef::new(ServerTraffic::ServerId).text().not_null().primary_key())
                    .col(ColumnDef::new(ServerTraffic::Enabled).boolean().not_null().default(false))
                    .col(ColumnDef::new(ServerTraffic::IpMode).text().not_null().default("hashed"))
                    .col(
                        ColumnDef::new(ServerTraffic::LogOffset)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(
                        ColumnDef::new(ServerTraffic::AccessLogAdded)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(ServerTraffic::CollectedAt).timestamp_with_time_zone())
                    .col(
                        ColumnDef::new(ServerTraffic::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(ServerTraffic::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(TrafficRollup::Table)
                    .col(ColumnDef::new(TrafficRollup::ServerId).text().not_null())
                    .col(ColumnDef::new(TrafficRollup::ResourceType).text().not_null())
                    .col(ColumnDef::new(TrafficRollup::ResourceId).text().not_null())
                    .col(ColumnDef::new(TrafficRollup::Grain).text().not_null())
                    .col(
                        ColumnDef::new(TrafficRollup::Bucket).timestamp_with_time_zone().not_null(),
                    )
                    .col(ColumnDef::new(TrafficRollup::Dimension).text().not_null())
                    .col(ColumnDef::new(TrafficRollup::Value).text().not_null())
                    .col(
                        ColumnDef::new(TrafficRollup::Requests).big_integer().not_null().default(0),
                    )
                    .col(ColumnDef::new(TrafficRollup::BytesIn).big_integer().not_null().default(0))
                    .col(
                        ColumnDef::new(TrafficRollup::BytesOut).big_integer().not_null().default(0),
                    )
                    .col(ColumnDef::new(TrafficRollup::S2Xx).big_integer().not_null().default(0))
                    .col(ColumnDef::new(TrafficRollup::S3Xx).big_integer().not_null().default(0))
                    .col(ColumnDef::new(TrafficRollup::S4Xx).big_integer().not_null().default(0))
                    .col(ColumnDef::new(TrafficRollup::S5Xx).big_integer().not_null().default(0))
                    .col(
                        ColumnDef::new(TrafficRollup::DurationMsSum)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(TrafficRollup::Folded).boolean().not_null().default(false))
                    .col(
                        ColumnDef::new(TrafficRollup::UpdatedAt)
                            .timestamp_with_time_zone()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .primary_key(
                        Index::create()
                            .col(TrafficRollup::ServerId)
                            .col(TrafficRollup::ResourceType)
                            .col(TrafficRollup::ResourceId)
                            .col(TrafficRollup::Grain)
                            .col(TrafficRollup::Bucket)
                            .col(TrafficRollup::Dimension)
                            .col(TrafficRollup::Value),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_traffic_rollup_resource")
                    .table(TrafficRollup::Table)
                    .col(TrafficRollup::ResourceType)
                    .col(TrafficRollup::ResourceId)
                    .col(TrafficRollup::Grain)
                    .col(TrafficRollup::Bucket)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_traffic_rollup_grain_bucket")
                    .table(TrafficRollup::Table)
                    .col(TrafficRollup::Grain)
                    .col(TrafficRollup::Bucket)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_traffic_rollup_unfolded")
                    .table(TrafficRollup::Table)
                    .col(TrafficRollup::Bucket)
                    .and_where(Expr::col(TrafficRollup::Grain).eq("hourly"))
                    .and_where(Expr::col(TrafficRollup::Folded).eq(false))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(TrafficRollup::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ServerTraffic::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum ServerTraffic {
    Table,
    #[sea_orm(iden = "server_id")]
    ServerId,
    #[sea_orm(iden = "enabled")]
    Enabled,
    #[sea_orm(iden = "ip_mode")]
    IpMode,
    #[sea_orm(iden = "log_offset")]
    LogOffset,
    #[sea_orm(iden = "access_log_added")]
    AccessLogAdded,
    #[sea_orm(iden = "collected_at")]
    CollectedAt,
    #[sea_orm(iden = "created_at")]
    CreatedAt,
    #[sea_orm(iden = "updated_at")]
    UpdatedAt,
}

#[derive(DeriveIden)]
enum TrafficRollup {
    Table,
    #[sea_orm(iden = "server_id")]
    ServerId,
    #[sea_orm(iden = "resource_type")]
    ResourceType,
    #[sea_orm(iden = "resource_id")]
    ResourceId,
    #[sea_orm(iden = "grain")]
    Grain,
    #[sea_orm(iden = "bucket")]
    Bucket,
    #[sea_orm(iden = "dimension")]
    Dimension,
    #[sea_orm(iden = "value")]
    Value,
    #[sea_orm(iden = "requests")]
    Requests,
    #[sea_orm(iden = "bytes_in")]
    BytesIn,
    #[sea_orm(iden = "bytes_out")]
    BytesOut,
    #[sea_orm(iden = "s2xx")]
    S2Xx,
    #[sea_orm(iden = "s3xx")]
    S3Xx,
    #[sea_orm(iden = "s4xx")]
    S4Xx,
    #[sea_orm(iden = "s5xx")]
    S5Xx,
    #[sea_orm(iden = "duration_ms_sum")]
    DurationMsSum,
    #[sea_orm(iden = "folded")]
    Folded,
    #[sea_orm(iden = "updated_at")]
    UpdatedAt,
}
