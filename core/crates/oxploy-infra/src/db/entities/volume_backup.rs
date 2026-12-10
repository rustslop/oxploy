//! Maps to: dokploy/packages/server/src/db/schema/VolumeBackup.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::ServiceType;

/// Volume backup configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "volume_backup")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "volumeBackupId")]
    pub volume_backup_id: String,
    pub name: String,
    pub volume_name: String,
    pub prefix: String,
    pub service_type: ServiceType,
    pub app_name: String,
    pub service_name: Option<String>,
    pub turn_off: bool,
    pub cron_expression: String,
    pub keep_latest_count: Option<i32>,
    pub enabled: Option<bool>,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "postgresId")]
    pub postgres_id: Option<String>,
    #[sea_orm(column_name = "mariadbId")]
    pub mariadb_id: Option<String>,
    #[sea_orm(column_name = "mongoId")]
    pub mongo_id: Option<String>,
    #[sea_orm(column_name = "mysqlId")]
    pub mysql_id: Option<String>,
    #[sea_orm(column_name = "redisId")]
    pub redis_id: Option<String>,
    #[sea_orm(column_name = "libsqlId")]
    pub libsql_id: Option<String>,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    pub created_at: String,
    #[sea_orm(column_name = "destinationId")]
    pub destination_id: String,
    /// Optional second S3 destination that receives a copy after the primary upload (BAK-013).
    pub replica_destination_id: Option<String>,
    /// When the volume backup last completed successfully (BAK-014).
    pub last_success_at: Option<TimeDateTimeWithTimeZone>,
    /// When a missed-backup alert was sent for the current overdue window; cleared on success.
    pub missing_alert_sent_at: Option<TimeDateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
    #[sea_orm(
        belongs_to = "super::postgres::Entity",
        from = "Column::PostgresId",
        to = "super::postgres::Column::PostgresId"
    )]
    Postgres,
    #[sea_orm(
        belongs_to = "super::mariadb::Entity",
        from = "Column::MariadbId",
        to = "super::mariadb::Column::MariadbId"
    )]
    Mariadb,
    #[sea_orm(
        belongs_to = "super::mongo::Entity",
        from = "Column::MongoId",
        to = "super::mongo::Column::MongoId"
    )]
    Mongo,
    #[sea_orm(
        belongs_to = "super::mysql::Entity",
        from = "Column::MysqlId",
        to = "super::mysql::Column::MysqlId"
    )]
    Mysql,
    #[sea_orm(
        belongs_to = "super::redis::Entity",
        from = "Column::RedisId",
        to = "super::redis::Column::RedisId"
    )]
    Redis,
    #[sea_orm(
        belongs_to = "super::libsql::Entity",
        from = "Column::LibsqlId",
        to = "super::libsql::Column::LibsqlId"
    )]
    Libsql,
    #[sea_orm(
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
    #[sea_orm(
        belongs_to = "super::destination::Entity",
        from = "Column::DestinationId",
        to = "super::destination::Column::DestinationId"
    )]
    Destination,
}

impl ActiveModelBehavior for ActiveModel {}
