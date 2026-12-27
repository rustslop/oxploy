//! Maps to: dokploy/packages/server/src/db/schema/Notification.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::NotificationType;

/// Notification channel configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notification")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "notificationId")]
    pub notification_id: String,
    pub name: String,
    pub app_deploy: bool,
    pub app_build_error: bool,
    pub database_backup: bool,
    pub volume_backup: bool,
    pub server_restart: bool,
    pub server_backup: bool,
    pub docker_cleanup: bool,
    pub server_threshold: bool,
    /// A resource's live status changed (RUN-032, NTF-009).
    pub container_status_changed: bool,
    /// A resource was stopped because it reached the restart limit (RUN-033,
    /// NTF-010).
    pub restart_limit_reached: bool,
    /// A newer image exists for an application that checks for one (APP-020,
    /// NTF-027). Off until a channel turns it on.
    pub image_update_available: bool,
    /// The proxy of a server runs an older version than the recommended one
    /// (PRX-011). Off until a channel turns it on.
    pub proxy_outdated: bool,
    /// The proxy of a server stopped answering and the watchdog restarted it,
    /// or Docker restarted it on its own (PRX-019). Off until a channel turns
    /// it on.
    pub proxy_down: bool,
    /// A server has package updates waiting (SRV-010). Off until a channel
    /// turns it on.
    #[sea_orm(column_name = "serverUpdatesPending")]
    pub server_updates_pending: bool,
    /// Making a server at a cloud provider failed, and the server stays
    /// there until it is deleted (CLD-007). Off until a channel turns it on.
    #[sea_orm(column_name = "cloudProvisionFailed")]
    pub cloud_provision_failed: bool,
    /// The health monitor restarted an application that kept failing, or
    /// stopped restarting it at its limit (OBS-023). Off until a channel
    /// turns it on.
    #[sea_orm(column_name = "appUnhealthy")]
    pub app_unhealthy: bool,
    /// A backup failed, or a schedule made none in time (NTF-011). Off until
    /// a channel turns it on.
    pub backup_failed: bool,
    /// A server stopped answering its check, and answers again (NTF-012).
    /// Off until a channel turns it on.
    pub server_unreachable: bool,
    /// The disk of a server is fuller than its threshold (NTF-013). Off
    /// until a channel turns it on.
    pub high_disk_usage: bool,
    /// A certificate of the proxy runs out in less than 14 days (NTF-016).
    /// Off until a channel turns it on.
    pub certificate_expiring: bool,
    /// An API token runs out in less than 7 days (NTF-017). Off until a
    /// channel turns it on.
    pub api_token_expiring: bool,
    /// A scheduled task finished, well or badly (NTF-018). Off until a
    /// channel turns it on.
    pub scheduled_task: bool,
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028). Off
    /// until a channel turns it on.
    pub swarm_unhealthy: bool,
    /// A server agent or component version differs from the panel (NTF-028).
    /// Off until a channel turns it on.
    pub version_mismatch: bool,
    /// Scheduled weekly summary digest (NTF-030). Off until a channel turns it
    /// on.
    pub weekly_digest: bool,
    /// An application-observability alarm fired or resolved (APM-015,
    /// P23.S06). Off until a channel turns it on.
    pub observability_alarm: bool,
    /// A security event of the instance or the organization (NTF-033). Off until a channel turns it on.
    pub security_alert: bool,
    /// The projects this channel is limited to; `None` means all of them (NTF-034).
    pub project_ids: Option<Json>,
    pub notification_type: NotificationType,
    pub created_at: String,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: String,
    #[sea_orm(column_name = "slackId")]
    pub slack_id: Option<String>,
    #[sea_orm(column_name = "telegramId")]
    pub telegram_id: Option<String>,
    #[sea_orm(column_name = "discordId")]
    pub discord_id: Option<String>,
    #[sea_orm(column_name = "emailId")]
    pub email_id: Option<String>,
    #[sea_orm(column_name = "resendId")]
    pub resend_id: Option<String>,
    #[sea_orm(column_name = "gotifyId")]
    pub gotify_id: Option<String>,
    #[sea_orm(column_name = "ntfyId")]
    pub ntfy_id: Option<String>,
    #[sea_orm(column_name = "mattermostId")]
    pub mattermost_id: Option<String>,
    #[sea_orm(column_name = "customId")]
    pub custom_id: Option<String>,
    #[sea_orm(column_name = "larkId")]
    pub lark_id: Option<String>,
    #[sea_orm(column_name = "pushoverId")]
    pub pushover_id: Option<String>,
    #[sea_orm(column_name = "teamsId")]
    pub teams_id: Option<String>,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::slack::Entity",
        from = "Column::SlackId",
        to = "super::slack::Column::SlackId"
    )]
    Slack,
    #[sea_orm(
        belongs_to = "super::telegram::Entity",
        from = "Column::TelegramId",
        to = "super::telegram::Column::TelegramId"
    )]
    Telegram,
    #[sea_orm(
        belongs_to = "super::discord::Entity",
        from = "Column::DiscordId",
        to = "super::discord::Column::DiscordId"
    )]
    Discord,
    #[sea_orm(
        belongs_to = "super::email_notification::Entity",
        from = "Column::EmailId",
        to = "super::email_notification::Column::EmailId"
    )]
    EmailNotification,
    #[sea_orm(
        belongs_to = "super::resend::Entity",
        from = "Column::ResendId",
        to = "super::resend::Column::ResendId"
    )]
    Resend,
    #[sea_orm(
        belongs_to = "super::gotify::Entity",
        from = "Column::GotifyId",
        to = "super::gotify::Column::GotifyId"
    )]
    Gotify,
    #[sea_orm(
        belongs_to = "super::ntfy::Entity",
        from = "Column::NtfyId",
        to = "super::ntfy::Column::NtfyId"
    )]
    Ntfy,
    #[sea_orm(
        belongs_to = "super::mattermost::Entity",
        from = "Column::MattermostId",
        to = "super::mattermost::Column::MattermostId"
    )]
    Mattermost,
    #[sea_orm(
        belongs_to = "super::custom_notification::Entity",
        from = "Column::CustomId",
        to = "super::custom_notification::Column::CustomId"
    )]
    CustomNotification,
    #[sea_orm(
        belongs_to = "super::lark::Entity",
        from = "Column::LarkId",
        to = "super::lark::Column::LarkId"
    )]
    Lark,
    #[sea_orm(
        belongs_to = "super::pushover::Entity",
        from = "Column::PushoverId",
        to = "super::pushover::Column::PushoverId"
    )]
    Pushover,
    #[sea_orm(
        belongs_to = "super::teams::Entity",
        from = "Column::TeamsId",
        to = "super::teams::Column::TeamsId"
    )]
    Teams,
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
