//! Maps to: dokploy/packages/server/src/db/schema/Custom.ts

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
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
