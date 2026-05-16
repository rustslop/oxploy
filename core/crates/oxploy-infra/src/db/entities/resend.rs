//! Maps to: dokploy/packages/server/src/db/schema/Resend.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Resend notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resend")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "resendId")]
    pub resend_id: String,
    pub api_key: String,
    pub from_address: String,
    pub to_addresses: Json,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::ResendId",
        to = "super::notification::Column::ResendId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
