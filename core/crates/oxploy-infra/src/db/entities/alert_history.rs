//! The `alert_history` table: persisted record of every emitted alert with its
//! state and resolution (NTF-029; P13.S04).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One recorded alert in history.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "alert_history")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "event")]
    pub event: String,
    #[sea_orm(column_name = "resource_type")]
    pub resource_type: Option<String>,
    #[sea_orm(column_name = "resource_id")]
    pub resource_id: Option<String>,
    #[sea_orm(column_name = "severity")]
    pub severity: String,
    #[sea_orm(column_name = "title")]
    pub title: String,
    #[sea_orm(column_name = "body")]
    pub body: String,
    #[sea_orm(column_name = "fields")]
    pub fields: Option<Json>,
    #[sea_orm(column_name = "state")]
    pub state: String,
    #[sea_orm(column_name = "resolution")]
    pub resolution: Option<String>,
    #[sea_orm(column_name = "resolution_note")]
    pub resolution_note: Option<String>,
    #[sea_orm(column_name = "resolved_by")]
    pub resolved_by: Option<String>,
    #[sea_orm(column_name = "channels_subscribed")]
    pub channels_subscribed: i32,
    #[sea_orm(column_name = "channels_delivered")]
    pub channels_delivered: i32,
    #[sea_orm(column_name = "occurrences")]
    pub occurrences: i32,
    #[sea_orm(column_name = "opened_at")]
    pub opened_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "last_seen_at")]
    pub last_seen_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "resolved_at")]
    pub resolved_at: Option<TimeDateTimeWithTimeZone>,
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
