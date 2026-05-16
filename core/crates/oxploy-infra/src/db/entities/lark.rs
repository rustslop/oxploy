//! Maps to: dokploy/packages/server/src/db/schema/Lark.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Lark notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "lark")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "larkId")]
    pub lark_id: String,
    pub webhook_url: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::LarkId",
        to = "super::notification::Column::LarkId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
