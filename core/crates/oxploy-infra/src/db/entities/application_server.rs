//! The servers an application deploys to besides its primary one (RUN-025).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One more server an application deploys to, besides the one its `serverId`
/// names. A deploy of the application makes one job for each of them.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "application_server")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "applicationId")]
    pub application_id: String,
    #[sea_orm(primary_key, auto_increment = false, column_name = "serverId")]
    pub server_id: String,
    /// The managed network to attach to on that server (RUN-024).
    #[sea_orm(column_name = "networkId")]
    pub network_id: Option<String>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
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
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl Related<super::application::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Application.def()
    }
}

impl Related<super::server::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Server.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
