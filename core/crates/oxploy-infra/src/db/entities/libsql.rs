//! Maps to: dokploy/packages/server/src/db/schema/Libsql.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{ApplicationStatus, SqldNode};

/// Managed libSQL (sqld) service.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "libsql")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "libsqlId")]
    pub libsql_id: String,
    pub name: String,
    #[sea_orm(unique)]
    pub app_name: String,
    pub description: Option<String>,
    pub database_user: String,
    pub database_password: String,
    pub sqld_node: SqldNode,
    pub sqld_primary_url: Option<String>,
    pub enable_namespaces: bool,
    pub docker_image: String,
    pub command: Option<String>,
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
    pub external_grpc_port: Option<i32>,
    pub external_admin_port: Option<i32>,
    pub application_status: ApplicationStatus,
    pub health_check_swarm: Option<Json>,
    pub restart_policy_swarm: Option<Json>,
    pub placement_swarm: Option<Json>,
    pub update_config_swarm: Option<Json>,
    pub rollback_config_swarm: Option<Json>,
    pub mode_swarm: Option<Json>,
    pub labels_swarm: Option<Json>,
    pub network_swarm: Option<Json>,
    pub stop_grace_period_swarm: Option<i64>,
    pub endpoint_spec_swarm: Option<Json>,
    pub ulimits_swarm: Option<Json>,
    pub replicas: i32,
    pub created_at: String,
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// Target managed Docker network for this database (RUN-024).
    #[sea_orm(column_name = "networkId")]
    pub network_id: Option<String>,
    /// Managed networks to attach (upstream `networkIds`, stored as jsonb).
    #[sea_orm(column_name = "networkIds")]
    pub network_ids: Option<Json>,
    /// Skip the default `oxploy-network` attachment.
    #[sea_orm(column_name = "detachDefaultNetwork")]
    pub detach_default_network: bool,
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
