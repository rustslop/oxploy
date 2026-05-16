//! Maps to: dokploy/packages/server/src/db/schema/Slack.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Slack notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "slack")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "slackId")]
    pub slack_id: String,
    pub webhook_url: String,
    pub channel: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::SlackId",
        to = "super::notification::Column::SlackId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
