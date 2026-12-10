//! The `notification_route_channel` join table linking routing rules to
//! notification channels (NTF-031; P13.S04).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Channel assignment for a notification routing rule.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "notification_route_channel")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "route_id")]
    pub route_id: String,
    #[sea_orm(primary_key, auto_increment = false, column_name = "notification_id")]
    pub notification_id: String,
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification_route::Entity",
        from = "Column::RouteId",
        to = "super::notification_route::Column::Id"
    )]
    Route,
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::NotificationId",
        to = "super::notification::Column::NotificationId"
    )]
    Notification,
}

impl Related<super::notification_route::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Route.def()
    }
}

impl Related<super::notification::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Notification.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
