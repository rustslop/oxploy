//! Maps to: dokploy/packages/server/src/db/schema/network.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::NetworkDriver;

/// Managed Docker network.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "network")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "networkId")]
    pub network_id: String,
    pub name: String,
    /// Docker's internal network ID once created (upstream `dockerId`).
    #[sea_orm(column_name = "dockerId")]
    pub docker_id: Option<String>,
    pub driver: NetworkDriver,
    pub internal: bool,
    pub attachable: bool,
    #[sea_orm(column_name = "enableIPv4")]
    pub enable_ipv4: bool,
    #[sea_orm(column_name = "enableIPv6")]
    pub enable_ipv6: bool,
    pub mtu: Option<i32>,
    /// IPAM configuration (upstream: `{ driver?, config?: [{ subnet, gateway, ipRange }] }`).
    pub ipam: Option<Json>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl ActiveModelBehavior for ActiveModel {}
