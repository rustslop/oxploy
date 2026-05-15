//! Maps to: dokploy/packages/server/src/db/schema/Port.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::{ProtocolType, PublishModeType};

/// Port publication configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "port")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "portId")]
    pub port_id: String,
    pub published_port: i32,
    pub publish_mode: PublishModeType,
    pub target_port: i32,
    pub protocol: ProtocolType,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
}

impl ActiveModelBehavior for ActiveModel {}
