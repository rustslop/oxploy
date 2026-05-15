//! Maps to: dokploy/packages/server/src/db/schema/AI.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// AI provider configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "aiId")]
    pub ai_id: String,
    pub name: String,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub is_enabled: bool,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    pub created_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
