//! The `notification_route` table: rules routing catalog events and severity
//! ranges to notification channels (NTF-031; P13.S04).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One notification routing rule.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "notification_route")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "name")]
    pub name: String,
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    #[sea_orm(column_name = "match_all_events")]
    pub match_all_events: bool,
    #[sea_orm(column_name = "events")]
    pub events: Json,
    #[sea_orm(column_name = "min_severity")]
    pub min_severity: String,
    #[sea_orm(column_name = "max_severity")]
    pub max_severity: String,
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::notification_route_channel::Entity")]
    Channels,
}

impl Related<super::notification_route_channel::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Channels.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
