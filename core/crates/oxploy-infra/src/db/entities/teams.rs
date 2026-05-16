//! Maps to: dokploy/packages/server/src/db/schema/Teams.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Microsoft Teams notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "teams")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "teamsId")]
    pub teams_id: String,
    pub webhook_url: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::TeamsId",
        to = "super::notification::Column::TeamsId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
