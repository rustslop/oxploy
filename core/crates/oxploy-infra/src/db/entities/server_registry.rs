//! A registry attached to a server (SRV-023, P11.S06).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A registry whose credentials a deploy on the server logs in with.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server_registry")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "serverId")]
    pub server_id: String,
    #[sea_orm(primary_key, auto_increment = false, column_name = "registryId")]
    pub registry_id: String,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
    #[sea_orm(
        belongs_to = "super::registry::Entity",
        from = "Column::RegistryId",
        to = "super::registry::Column::RegistryId"
    )]
    Registry,
}

impl Related<super::server::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Server.def()
    }
}

impl Related<super::registry::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Registry.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
