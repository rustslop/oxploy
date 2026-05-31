//! Maps to: dokploy/packages/server/src/db/schema/Backup.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::{BackupStrategy, BackupType, DatabaseType};

/// Database or compose backup configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "backup")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "backupId")]
    pub backup_id: String,
    #[sea_orm(unique)]
    pub app_name: String,
    pub schedule: String,
    pub enabled: Option<bool>,
    pub database: String,
    pub prefix: String,
    pub service_name: Option<String>,
    #[sea_orm(column_name = "destinationId")]
    pub destination_id: String,
    pub keep_latest_count: Option<i32>,
    pub backup_type: BackupType,
    pub database_type: DatabaseType,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    #[sea_orm(column_name = "postgresId")]
    pub postgres_id: Option<String>,
    #[sea_orm(column_name = "mariadbId")]
    pub mariadb_id: Option<String>,
    #[sea_orm(column_name = "mysqlId")]
    pub mysql_id: Option<String>,
    #[sea_orm(column_name = "mongoId")]
    pub mongo_id: Option<String>,
    #[sea_orm(column_name = "libsqlId")]
    pub libsql_id: Option<String>,
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    pub metadata: Option<Json>,
    /// Backup strategy: full (default) or incremental.
    pub backup_strategy: BackupStrategy,
    /// S3 key of the most recent full backup (base for incremental deltas).
    pub last_full_backup_s3_key: Option<String>,
    /// Max incremental chain length before forcing a new full (default: 6).
    pub incremental_max_chain: Option<i32>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::destination::Entity",
        from = "Column::DestinationId",
        to = "super::destination::Column::DestinationId"
    )]
    Destination,
    #[sea_orm(
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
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
        belongs_to = "super::mysql::Entity",
        from = "Column::MysqlId",
        to = "super::mysql::Column::MysqlId"
    )]
    Mysql,
    #[sea_orm(
        belongs_to = "super::mongo::Entity",
        from = "Column::MongoId",
        to = "super::mongo::Column::MongoId"
    )]
    Mongo,
    #[sea_orm(
        belongs_to = "super::libsql::Entity",
        from = "Column::LibsqlId",
        to = "super::libsql::Column::LibsqlId"
    )]
    Libsql,
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl ActiveModelBehavior for ActiveModel {}
