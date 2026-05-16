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

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::MattermostId",
        to = "super::notification::Column::MattermostId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
