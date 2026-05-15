//! Maps to: dokploy/packages/server/src/db/schema/Redirect.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// URL redirect rule.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "redirect")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "redirectId")]
    pub redirect_id: String,
    pub regex: String,
    pub replacement: String,
    pub permanent: bool,
    pub unique_config_key: Option<i32>,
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
