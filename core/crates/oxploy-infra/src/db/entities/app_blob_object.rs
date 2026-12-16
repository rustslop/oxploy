//! The \`app_blob_object\` table (P24).
use sea_orm::entity::prelude::*;

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_blob_object")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    #[sea_orm(column_name = "key")]
    pub key: String,
    #[sea_orm(column_name = "content_type")]
    pub content_type: String,
    #[sea_orm(column_name = "size_bytes")]
    pub size_bytes: i64,
    #[sea_orm(column_name = "storage_key")]
    pub storage_key: String,
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(missing_docs)]
#[allow(clippy::empty_enums)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
