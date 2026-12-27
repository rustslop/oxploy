//! The \`app_service_settings\` table: per-project app services (P24).
//! See migration \`m20261216_000003_create_app_services\` and \`oxploy_api::routers::app_services\`.

use sea_orm::entity::prelude::*;

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_service_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    #[sea_orm(column_name = "project_id")]
    pub project_id: String,
    #[sea_orm(column_name = "organization_id")]
    pub organization_id: String,
    #[sea_orm(column_name = "enabled")]
    pub enabled: bool,
    #[sea_orm(column_name = "service_token_hash")]
    pub service_token_hash: String,
    #[sea_orm(column_name = "kv_enabled")]
    pub kv_enabled: bool,
    #[sea_orm(column_name = "kv_database_id")]
    pub kv_database_id: Option<String>,
    #[sea_orm(column_name = "kv_quota_bytes")]
    pub kv_quota_bytes: i64,
    #[sea_orm(column_name = "kv_used_bytes")]
    pub kv_used_bytes: i64,
    #[sea_orm(column_name = "blob_enabled")]
    pub blob_enabled: bool,
    #[sea_orm(column_name = "blob_endpoint")]
    pub blob_endpoint: String,
    #[sea_orm(column_name = "blob_bucket")]
    pub blob_bucket: String,
    #[sea_orm(column_name = "blob_region")]
    pub blob_region: String,
    #[sea_orm(column_name = "blob_access_key_id")]
    pub blob_access_key_id: String,
    #[sea_orm(column_name = "blob_secret_key_encrypted")]
    pub blob_secret_key_encrypted: String,
    #[sea_orm(column_name = "blob_prefix")]
    pub blob_prefix: String,
    #[sea_orm(column_name = "blob_quota_bytes")]
    pub blob_quota_bytes: i64,
    #[sea_orm(column_name = "blob_used_bytes")]
    pub blob_used_bytes: i64,
    #[sea_orm(column_name = "email_enabled")]
    pub email_enabled: bool,
    #[sea_orm(column_name = "email_provider")]
    pub email_provider: String,
    #[sea_orm(column_name = "smtp_host")]
    pub smtp_host: String,
    #[sea_orm(column_name = "smtp_port")]
    pub smtp_port: i32,
    #[sea_orm(column_name = "smtp_username")]
    pub smtp_username: String,
    #[sea_orm(column_name = "smtp_password_encrypted")]
    pub smtp_password_encrypted: String,
    #[sea_orm(column_name = "smtp_use_tls")]
    pub smtp_use_tls: bool,
    #[sea_orm(column_name = "ses_region")]
    pub ses_region: String,
    #[sea_orm(column_name = "ses_access_key_id")]
    pub ses_access_key_id: String,
    #[sea_orm(column_name = "ses_secret_key_encrypted")]
    pub ses_secret_key_encrypted: String,
    #[sea_orm(column_name = "from_email")]
    pub from_email: String,
    #[sea_orm(column_name = "from_name")]
    pub from_name: String,
    #[sea_orm(column_name = "email_domain")]
    pub email_domain: String,
    #[sea_orm(column_name = "dkim_selector")]
    pub dkim_selector: String,
    #[sea_orm(column_name = "dkim_private_key_encrypted")]
    pub dkim_private_key_encrypted: String,
    #[sea_orm(column_name = "dkim_public_key_b64")]
    pub dkim_public_key_b64: String,
    #[sea_orm(column_name = "email_dns_provider_id")]
    pub email_dns_provider_id: Option<String>,
    #[sea_orm(column_name = "tracking_enabled")]
    pub tracking_enabled: bool,
    #[sea_orm(column_name = "ses_sns_topic_arn")]
    pub ses_sns_topic_arn: String,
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
