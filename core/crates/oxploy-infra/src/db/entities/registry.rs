//! Maps to: dokploy/packages/server/src/db/schema/Registry.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::RegistryType;

/// Container registry configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "registry")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "registryId")]
    pub registry_id: String,
    pub registry_name: String,
    pub image_prefix: Option<String>,
    pub username: String,
    pub password: String,
    pub registry_url: String,
    pub created_at: String,
    pub registry_type: RegistryType,
    pub organization_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
    #[sea_orm(has_many = "super::server_registry::Entity")]
    ServerRegistries,
}

impl Related<super::server_registry::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ServerRegistries.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
