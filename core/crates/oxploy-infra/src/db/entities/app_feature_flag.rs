//! The \`app_feature_flag\` table (P24).
use sea_orm::entity::prelude::*;

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_feature_flag")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    #[sea_orm(column_name = "environment")]
    pub environment: String,
    #[sea_orm(column_name = "key")]
    pub key: String,
    #[sea_orm(column_name = "kind")]
    pub kind: String,
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    #[sea_orm(column_name = "percentage")]
    pub percentage: i32,
    #[sea_orm(column_name = "description")]
    pub description: String,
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
