//! Maps to: dokploy/packages/server/src/db/schema/Discord.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Discord notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "discord")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "discordId")]
    pub discord_id: String,
    pub webhook_url: String,
    pub decoration: Option<bool>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::DiscordId",
        to = "super::notification::Column::DiscordId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
