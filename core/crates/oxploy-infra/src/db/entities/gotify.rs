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

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::GotifyId",
        to = "super::notification::Column::GotifyId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
