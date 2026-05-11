//! Maps to: dokploy/packages/server/src/db/schema/Security.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Basic-auth security record.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "security")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "securityId")]
    pub security_id: String,
    pub username: String,
    pub password: String,
    pub created_at: String,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
}

impl ActiveModelBehavior for ActiveModel {}
