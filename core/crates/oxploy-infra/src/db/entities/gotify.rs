//! Maps to: dokploy/packages/server/src/db/schema/Gotify.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Gotify notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "gotify")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "gotifyId")]
    pub gotify_id: String,
    pub server_url: String,
    pub app_token: String,
    pub priority: i32,
    pub decoration: Option<bool>,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
