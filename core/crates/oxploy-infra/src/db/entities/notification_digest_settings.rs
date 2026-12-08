//! The `notification_digest_settings` table: persisted schedule and delivery
//! watermark for the weekly digest job (NTF-030; P13.S04).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Weekly digest schedule configuration and last-sent metadata.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "notification_digest_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    #[sea_orm(column_name = "cron_expression")]
    pub cron_expression: String,
    #[sea_orm(column_name = "last_sent_at")]
    pub last_sent_at: Option<TimeDateTimeWithTimeZone>,
    #[sea_orm(column_name = "last_window_start")]
    pub last_window_start: Option<TimeDateTimeWithTimeZone>,
    #[sea_orm(column_name = "last_window_end")]
    pub last_window_end: Option<TimeDateTimeWithTimeZone>,
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
