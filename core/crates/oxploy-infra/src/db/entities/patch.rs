//! Maps to: dokploy/packages/server/src/db/schema/Patch.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::PatchType;

/// Compose/application patch record.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "patch")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "patchId")]
    pub patch_id: String,
    pub patch_type: PatchType,
    pub file_path: String,
    pub enabled: bool,
    pub content: String,
    pub created_at: String,
    pub updated_at: Option<String>,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
    #[sea_orm(
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
}

impl ActiveModelBehavior for ActiveModel {}
