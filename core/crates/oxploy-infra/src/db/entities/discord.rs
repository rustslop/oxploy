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

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
