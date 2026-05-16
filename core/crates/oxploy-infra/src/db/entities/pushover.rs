//! Maps to: dokploy/packages/server/src/db/schema/Pushover.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Pushover notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "pushover")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "pushoverId")]
    pub pushover_id: String,
    pub user_key: String,
    pub api_token: String,
    pub priority: i32,
    pub retry: Option<i32>,
    pub expire: Option<i32>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::PushoverId",
        to = "super::notification::Column::PushoverId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
