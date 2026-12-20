//! The \`app_email_message\` table (P24).
use sea_orm::entity::prelude::*;

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_email_message")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    #[sea_orm(column_name = "to_email")]
    pub to_email: String,
    #[sea_orm(column_name = "from_email")]
    pub from_email: String,
    #[sea_orm(column_name = "subject")]
    pub subject: String,
    #[sea_orm(column_name = "body_html")]
    pub body_html: String,
    #[sea_orm(column_name = "body_text")]
    pub body_text: String,
    #[sea_orm(column_name = "status")]
    pub status: String,
    #[sea_orm(column_name = "provider_message_id")]
    pub provider_message_id: Option<String>,
    #[sea_orm(column_name = "tracking_enabled")]
    pub tracking_enabled: bool,
    #[sea_orm(column_name = "tracking_token")]
    pub tracking_token: String,
    #[sea_orm(column_name = "error")]
    pub error: Option<String>,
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
