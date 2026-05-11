//! Maps to: dokploy/packages/server/src/db/schema/Teams.ts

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
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
