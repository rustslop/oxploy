//! Maps to: dokploy/packages/server/src/db/schema/Mount.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{MountType, ServiceType};

/// Volume/file mount configuration for services.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "mount")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "mountId")]
    pub mount_id: String,
    pub mount_type: MountType,
    pub host_path: Option<String>,
    pub volume_name: Option<String>,
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub service_type: ServiceType,
    pub mount_path: String,
    pub share_with_previews: bool,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    #[sea_orm(column_name = "libsqlId")]
    pub libsql_id: Option<String>,
    #[sea_orm(column_name = "mariadbId")]
    pub mariadb_id: Option<String>,
    #[sea_orm(column_name = "mongoId")]
    pub mongo_id: Option<String>,
    #[sea_orm(column_name = "mysqlId")]
    pub mysql_id: Option<String>,
    #[sea_orm(column_name = "postgresId")]
    pub postgres_id: Option<String>,
    #[sea_orm(column_name = "redisId")]
    pub redis_id: Option<String>,
    /// The database in `engine_database` the mount is for, with `service_type` `engine_database`.
    #[sea_orm(column_name = "engineDatabaseId")]
    pub engine_database_id: Option<String>,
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
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
    #[sea_orm(
        belongs_to = "super::libsql::Entity",
        from = "Column::LibsqlId",
        to = "super::libsql::Column::LibsqlId"
    )]
    Libsql,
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
        belongs_to = "super::postgres::Entity",
        from = "Column::PostgresId",
        to = "super::postgres::Column::PostgresId"
    )]
    Postgres,
    #[sea_orm(
        belongs_to = "super::redis::Entity",
        from = "Column::RedisId",
        to = "super::redis::Column::RedisId"
    )]
    Redis,
    #[sea_orm(
        belongs_to = "super::engine_database::Entity",
        from = "Column::EngineDatabaseId",
        to = "super::engine_database::Column::EngineDatabaseId"
    )]
    EngineDatabase,
}

impl ActiveModelBehavior for ActiveModel {}
