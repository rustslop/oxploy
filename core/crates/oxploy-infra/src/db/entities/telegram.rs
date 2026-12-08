//! Maps to: dokploy/packages/server/src/db/schema/Telegram.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Telegram notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "telegram")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "telegramId")]
    pub telegram_id: String,
    pub bot_token: String,
    pub chat_id: String,
    pub message_thread_id: Option<String>,
    /// Per-event Telegram topic/thread IDs keyed by `NotificationEvent::as_str` (NTF-026).
    pub event_thread_ids: Option<Json>,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
