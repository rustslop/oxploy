//! Maps to: dokploy/packages/server/src/db/schema/Backup.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{BackupType, DatabaseType};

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
    /// A KeyDB, Dragonfly, ClickHouse or SQLite database (P07.S02).
    #[sea_orm(column_name = "engineDatabaseId")]
    pub engine_database_id: Option<String>,
    /// A database service of a compose, recorded by its image (P06.S05).
    #[sea_orm(column_name = "serviceDatabaseId")]
    pub service_database_id: Option<String>,
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    pub metadata: Option<Json>,
    /// Whether backups include the encryption key (upstream 0174).
    #[sea_orm(column_name = "includeEncryptionKey")]
    pub include_encryption_key: bool,
    /// Whether a PostgreSQL backup keeps a continuous archive in its destination, so the
    /// database can be restored to a moment (P08.S05, BAK-022).
    #[sea_orm(column_name = "walArchiving")]
    pub wal_archiving: bool,
    /// Optional second S3 destination that receives a copy after the primary upload (BAK-013).
    pub replica_destination_id: Option<String>,
    /// CPU percentage the dump compression may use (BAK-017): `1` to `99`
    /// bounds the dump program with cpulimit where the image has it, else
    /// nice; `None` leaves it unbounded.
    #[sea_orm(column_name = "compressionCpuPercentage")]
    pub compression_cpu_percentage: Option<i32>,
    /// When the backup configuration was created (baseline for BAK-014 before any run succeeds).
    pub created_at: TimeDateTimeWithTimeZone,
    /// When the backup last completed successfully (BAK-014).
    pub last_success_at: Option<TimeDateTimeWithTimeZone>,
    /// When a missed-backup alert was sent for the current overdue window; cleared on success.
    pub missing_alert_sent_at: Option<TimeDateTimeWithTimeZone>,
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
    #[sea_orm(
        belongs_to = "super::compose_service_database::Entity",
        from = "Column::ServiceDatabaseId",
        to = "super::compose_service_database::Column::ServiceDatabaseId"
    )]
    ServiceDatabase,
}

impl ActiveModelBehavior for ActiveModel {}
