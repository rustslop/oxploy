//! Maps to: dokploy/packages/server/src/db/schema/Telegram.ts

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
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
