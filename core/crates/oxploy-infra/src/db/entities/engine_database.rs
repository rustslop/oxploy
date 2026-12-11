//! The engines that the shared engine path added: KeyDB, Dragonfly, ClickHouse and SQLite
//! (P07.S02). One table for all of them, told apart by `engine`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::ApplicationStatus;

/// A managed database of an engine whose row lives in this table.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "engine_database")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "engineDatabaseId")]
    pub engine_database_id: String,
    /// The engine's slug, as [`crate::databases::Engine::slug`] writes it.
    pub engine: String,
    pub name: String,
    #[sea_orm(unique)]
    pub app_name: String,
    #[sea_orm(nullable)]
    pub database_name: Option<String>,
    #[sea_orm(nullable)]
    pub database_user: Option<String>,
    pub database_password: String,
    pub description: Option<String>,
    pub docker_image: String,
    pub command: Option<String>,
    pub args: Option<Json>,
    pub env: Option<String>,

    /// The engine's own configuration file, mounted into the container by the deploy.
    pub config: Option<String>,
    /// `[{ "filename": ..., "content": ... }]`, run by the image on the first start alone.
    #[sea_orm(column_name = "initScripts")]
    pub init_scripts: Option<Json>,
    /// Whether the server speaks TLS, with a certificate the internal CA of its server issued
    /// (P07.S03).
    #[sea_orm(column_name = "enableSsl")]
    pub enable_ssl: bool,
    /// What a client is told to ask of the connection: `require`, `verify-ca` or `verify-full`.
    #[sea_orm(column_name = "sslMode")]
    pub ssl_mode: String,
    pub memory_reservation: Option<String>,
    pub external_port: Option<i32>,
    pub memory_limit: Option<String>,
    pub cpu_reservation: Option<String>,
    pub cpu_limit: Option<String>,
    pub application_status: ApplicationStatus,
    pub created_at: String,
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    #[sea_orm(column_name = "networkId")]
    pub network_id: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::environment::Entity",
        from = "Column::EnvironmentId",
        to = "super::environment::Column::EnvironmentId"
    )]
    Environment,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl ActiveModelBehavior for ActiveModel {}
