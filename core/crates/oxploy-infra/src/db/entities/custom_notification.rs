//! Maps to: dokploy/packages/server/src/db/schema/Custom.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Custom webhook notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "custom")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "customId")]
    pub custom_id: String,
    pub endpoint: String,
    pub headers: Option<Json>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::CustomId",
        to = "super::notification::Column::CustomId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
