//! Maps to: dokploy/packages/server/src/db/schema/Mattermost.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Mattermost notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "mattermost")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "mattermostId")]
    pub mattermost_id: String,
    pub webhook_url: String,
    pub channel: Option<String>,
    pub username: Option<String>,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
