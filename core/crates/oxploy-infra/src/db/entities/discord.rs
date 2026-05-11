//! Maps to: dokploy/packages/server/src/db/schema/Discord.ts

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
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
