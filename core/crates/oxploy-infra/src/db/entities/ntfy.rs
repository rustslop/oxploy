//! Maps to: dokploy/packages/server/src/db/schema/Ntfy.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Ntfy notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ntfy")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "ntfyId")]
    pub ntfy_id: String,
    pub server_url: String,
    pub topic: String,
    pub access_token: Option<String>,
    pub priority: i32,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::NtfyId",
        to = "super::notification::Column::NtfyId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
