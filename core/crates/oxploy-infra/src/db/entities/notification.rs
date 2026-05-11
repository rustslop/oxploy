//! Notification channel entity.

use sea_orm::entity::prelude::*;

/// Notification channel configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notifications")]
pub struct Model {
    /// Unique notification ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Notification channel type.
    pub notification_type: String,
    /// Webhook URL (Slack, Discord, generic).
    pub webhook_url: Option<String>,
    /// Channel ID (Discord).
    pub channel_id: Option<String>,
    /// Server URL (Gotify, ntfy).
    pub server_url: Option<String>,
    /// App token (Gotify).
    pub app_token: Option<String>,
    /// Access token (ntfy, Telegram).
    pub access_token: Option<String>,
    /// Chat ID (Telegram).
    pub chat_id: Option<String>,
    /// From email address.
    pub from_address: Option<String>,
    /// To email addresses (JSON array).
    pub to_addresses: Option<Json>,
    /// SMTP host.
    pub smtp_host: Option<String>,
    /// SMTP port.
    pub smtp_port: Option<i32>,
    /// SMTP username.
    pub smtp_user: Option<String>,
    /// SMTP password.
    pub smtp_password: Option<String>,
    /// Parent service type.
    pub service_type: Option<String>,
    /// Parent service ID.
    pub service_id: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
