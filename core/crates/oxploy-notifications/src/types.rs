//! Shared notification types.

#![allow(clippy::unusual_byte_groupings)]

use serde::{Deserialize, Serialize};

/// Supported notification channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationChannel {
    /// Slack incoming webhook.
    Slack,
    /// Telegram Bot API.
    Telegram,
    /// Discord webhook.
    Discord,
    /// Email via SMTP.
    Email,
    /// Gotify push server.
    Gotify,
    /// ntfy.sh push notifications.
    Ntfy,
    /// Generic webhook.
    Webhook,
    /// Resend email API.
    Resend,
    /// Mattermost incoming webhook.
    Mattermost,
    /// Lark/Feishu webhook.
    Lark,
    /// Microsoft Teams webhook.
    Teams,
    /// Pushover push notifications.
    Pushover,
}

impl NotificationChannel {
    /// Returns the string name of the channel.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Slack => "slack",
            Self::Telegram => "telegram",
            Self::Discord => "discord",
            Self::Email => "email",
            Self::Gotify => "gotify",
            Self::Ntfy => "ntfy",
            Self::Webhook => "webhook",
            Self::Resend => "resend",
            Self::Mattermost => "mattermost",
            Self::Lark => "lark",
            Self::Teams => "teams",
            Self::Pushover => "pushover",
        }
    }
}

impl std::fmt::Display for NotificationChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Events that can trigger a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationEvent {
    /// Application deployed successfully.
    AppDeploy,
    /// Application build failed.
    AppBuildError,
    /// Database backup completed.
    DatabaseBackup,
    /// Volume backup completed.
    VolumeBackup,
    /// Server (dokploy) backup completed.
    ServerBackup,
    /// Server restarted.
    ServerRestart,
    /// Docker cleanup completed.
    DockerCleanup,
    /// Server resource threshold exceeded.
    ServerThreshold,
    /// A resource's live status changed (NTF-009, emitted by P04.S08).
    ContainerStatusChanged,
    /// A resource was stopped because it reached the restart limit (NTF-010,
    /// emitted by P04.S08).
    RestartLimitReached,
    /// A newer image exists for an application that checks for one (NTF-027,
    /// emitted by the image update check, P05.S11).
    ImageUpdateAvailable,
    /// The proxy of a server runs an older version than the recommended one
    /// (PRX-011, emitted by the daily proxy version check).
    ProxyOutdated,
    /// The proxy of a server stopped answering and the watchdog restarted it,
    /// or Docker restarted it on its own (PRX-019, emitted by the proxy
    /// watchdog).
    ProxyDown,
    /// A server has package updates waiting (SRV-010, emitted by the daily
    /// patch check).
    ServerUpdatesPending,
    /// Making a server at a cloud provider failed, and the server stays
    /// there until it is deleted (CLD-007, emitted by the job that makes it).
    CloudProvisionFailed,
    /// The health monitor restarted an application that kept failing, or
    /// stopped restarting it at the limit of its policy (OBS-023, emitted by
    /// the health monitor).
    AppUnhealthy,
    /// A backup failed, or a schedule made none in time (NTF-011, emitted by
    /// the backup safety net, P08.S04).
    BackupFailed,
    /// A server stopped answering its check, and the message that says it
    /// answers again (NTF-012, emitted by the health jobs, P11.S05).
    ServerUnreachable,
    /// The disk of a server is fuller than its threshold (NTF-013, emitted by
    /// the health jobs, P11.S05).
    HighDiskUsage,
    /// A certificate of the proxy runs out in less than 14 days (NTF-016,
    /// emitted by the certificate check, P09.S07).
    CertificateExpiring,
    /// An API token runs out in less than 7 days (NTF-017, emitted by the
    /// token check, P14.S04).
    ApiTokenExpiring,
    /// A scheduled task finished, well or badly (NTF-018). Its success and its
    /// failure are two messages of one event.
    ScheduledTask,
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028).
    SwarmUnhealthy,
    /// A server agent or component version does not match the panel (NTF-028).
    VersionMismatch,
    /// Scheduled weekly summary digest (NTF-030).
    WeeklyDigest,
    /// An application-observability alarm fired or resolved: an uptime
    /// monitor failing, a cron check-in late, or an error alert rule
    /// over threshold (APM-015, P23.S06).
    ObservabilityAlarm,
    /// A security event an administrator should know of (NTF-033).
    SecurityAlert,
}

impl NotificationEvent {
    /// Every event of the catalog, in the order a channel's settings list
    /// them.
    pub const ALL: [Self; 27] = [
        Self::AppDeploy,
        Self::AppBuildError,
        Self::DatabaseBackup,
        Self::VolumeBackup,
        Self::ServerBackup,
        Self::ServerRestart,
        Self::DockerCleanup,
        Self::ServerThreshold,
        Self::ContainerStatusChanged,
        Self::RestartLimitReached,
        Self::ImageUpdateAvailable,
        Self::ProxyOutdated,
        Self::ProxyDown,
        Self::ServerUpdatesPending,
        Self::CloudProvisionFailed,
        Self::AppUnhealthy,
        Self::BackupFailed,
        Self::ServerUnreachable,
        Self::HighDiskUsage,
        Self::CertificateExpiring,
        Self::ApiTokenExpiring,
        Self::ScheduledTask,
        Self::SwarmUnhealthy,
        Self::VersionMismatch,
        Self::WeeklyDigest,
        Self::ObservabilityAlarm,
        Self::SecurityAlert,
    ];

    /// The event that `name` names, as [`as_str`](Self::as_str) spells it.
    /// `None` when the catalog has no such event, so a name read from a
    /// stored alert or a routing table never has to fail the one holding it.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == name)
    }

    /// Whether the event concerns a service of a project, so that a channel
    /// limited to projects only takes it when the project is known (NTF-034).
    /// The weekly digest sums up every project.
    #[must_use]
    pub fn is_project_event(&self) -> bool {
        matches!(
            self,
            Self::AppDeploy
                | Self::AppBuildError
                | Self::DatabaseBackup
                | Self::VolumeBackup
                | Self::BackupFailed
                | Self::ContainerStatusChanged
                | Self::RestartLimitReached
                | Self::ImageUpdateAvailable
                | Self::AppUnhealthy
                | Self::ScheduledTask
                | Self::ObservabilityAlarm
                | Self::WeeklyDigest
        )
    }

    /// Returns a human-readable label for the event.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::AppDeploy => "App Deploy",
            Self::AppBuildError => "Build Error",
            Self::DatabaseBackup => "Database Backup",
            Self::VolumeBackup => "Volume Backup",
            Self::ServerBackup => "Server Backup",
            Self::ServerRestart => "Server Restart",
            Self::DockerCleanup => "Docker Cleanup",
            Self::ServerThreshold => "Server Threshold",
            Self::ContainerStatusChanged => "Status Changed",
            Self::RestartLimitReached => "Restart Limit",
            Self::ImageUpdateAvailable => "Image Update",
            Self::ProxyOutdated => "Proxy Outdated",
            Self::ProxyDown => "Proxy Down",
            Self::ServerUpdatesPending => "Server Updates",
            Self::CloudProvisionFailed => "Cloud Provision Failed",
            Self::AppUnhealthy => "App Unhealthy",
            Self::BackupFailed => "Backup Failed",
            Self::ServerUnreachable => "Server Unreachable",
            Self::HighDiskUsage => "High Disk Usage",
            Self::CertificateExpiring => "Certificate Expiring",
            Self::ApiTokenExpiring => "API Token Expiring",
            Self::ScheduledTask => "Scheduled Task",
            Self::SwarmUnhealthy => "Swarm Unhealthy",
            Self::VersionMismatch => "Version Mismatch",
            Self::WeeklyDigest => "Weekly Digest",
            Self::ObservabilityAlarm => "Observability Alarm",
            Self::SecurityAlert => "Security Alert",
        }
    }

    /// Returns the string name of the event.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AppDeploy => "app_deploy",
            Self::AppBuildError => "app_build_error",
            Self::DatabaseBackup => "database_backup",
            Self::VolumeBackup => "volume_backup",
            Self::ServerBackup => "server_backup",
            Self::ServerRestart => "server_restart",
            Self::DockerCleanup => "docker_cleanup",
            Self::ServerThreshold => "server_threshold",
            Self::ContainerStatusChanged => "container_status_changed",
            Self::RestartLimitReached => "restart_limit_reached",
            Self::ImageUpdateAvailable => "image_update_available",
            Self::ProxyOutdated => "proxy_outdated",
            Self::ProxyDown => "proxy_down",
            Self::ServerUpdatesPending => "server_updates_pending",
            Self::CloudProvisionFailed => "cloud_provision_failed",
            Self::AppUnhealthy => "app_unhealthy",
            Self::BackupFailed => "backup_failed",
            Self::ServerUnreachable => "server_unreachable",
            Self::HighDiskUsage => "high_disk_usage",
            Self::CertificateExpiring => "certificate_expiring",
            Self::ApiTokenExpiring => "api_token_expiring",
            Self::ScheduledTask => "scheduled_task",
            Self::SwarmUnhealthy => "swarm_unhealthy",
            Self::VersionMismatch => "version_mismatch",
            Self::WeeklyDigest => "weekly_digest",
            Self::ObservabilityAlarm => "observability_alarm",
            Self::SecurityAlert => "security_alert",
        }
    }

    /// Returns `true` when this event is a deployment, backup result, or digest
    /// and must never be throttled (NTF-019, NTF-030).
    #[must_use]
    pub fn is_throttle_exempt(&self) -> bool {
        matches!(
            self,
            Self::AppDeploy
                | Self::AppBuildError
                | Self::DatabaseBackup
                | Self::VolumeBackup
                | Self::ServerBackup
                | Self::BackupFailed
                | Self::WeeklyDigest
        )
    }
}

impl std::fmt::Display for NotificationEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Message severity level.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum Severity {
    /// Informational.
    #[default]
    Info,
    /// Warning.
    Warn,
    /// Error.
    Error,
}

impl Severity {
    /// Every severity level in ascending order.
    pub const ALL: [Self; 3] = [Self::Info, Self::Warn, Self::Error];

    /// Parse a lowercase severity name (`"info"`, `"warn"`/`"warning"`, `"error"`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "info" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warn),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    /// Numeric rank in ascending order (`Info = 0`, `Warn = 1`, `Error = 2`).
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Info => 0,
            Self::Warn => 1,
            Self::Error => 2,
        }
    }

    /// Returns the string representation.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    /// Returns an emoji indicator.
    #[must_use]
    pub fn emoji(&self) -> &'static str {
        match self {
            Self::Info => "ℹ️",
            Self::Warn => "⚠️",
            Self::Error => "❌",
        }
    }

    /// Returns a hex color suitable for Discord embeds.
    #[must_use]
    pub fn discord_color(&self) -> u32 {
        match self {
            Self::Info => 0x3498_db,  // blue
            Self::Warn => 0xf39c_12,  // orange
            Self::Error => 0xe74c_3c, // red
        }
    }
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A notification message to be dispatched.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NotificationMessage {
    /// Message title.
    pub title: String,
    /// Message body / description.
    pub body: String,
    /// Severity level.
    pub severity: Severity,
    /// Optional URL associated with the event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional extra fields (key-value pairs).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: std::collections::BTreeMap<String, String>,
    /// The service the message is about, which decides which channels limited
    /// to projects take it. Never sent.
    #[serde(skip)]
    pub service_id: Option<String>,
    /// The project the message is about, when the emitter has no service.
    #[serde(skip)]
    pub project_id: Option<String>,
    /// When set, only the channels of these organizations take the message.
    #[serde(skip)]
    pub organization_ids: Option<Vec<String>>,
    /// The server the message is about. Never sent.
    #[serde(skip)]
    pub server_id: Option<String>,
    /// The organization that owns what the message is about, when it has
    /// neither a project nor a server. Never sent.
    #[serde(skip)]
    pub owner_organization_id: Option<String>,
}

impl NotificationMessage {
    /// Create a new notification message.
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            severity: Severity::default(),
            url: None,
            fields: std::collections::BTreeMap::new(),
            service_id: None,
            project_id: None,
            organization_ids: None,
            server_id: None,
            owner_organization_id: None,
        }
    }

    /// Name the service the message is about.
    pub fn service(mut self, service_id: impl Into<String>) -> Self {
        self.service_id = Some(service_id.into());
        self
    }

    /// Name the project the message is about.
    pub fn project(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    /// Name the server the message is about.
    pub fn server(mut self, server_id: impl Into<String>) -> Self {
        self.server_id = Some(server_id.into());
        self
    }

    /// Name the organization that owns what the message is about.
    pub fn organization(mut self, organization_id: impl Into<String>) -> Self {
        self.owner_organization_id = Some(organization_id.into());
        self
    }

    /// Set the severity.
    pub fn severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Set an associated URL.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Add a key-value field.
    pub fn field(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.insert(key.into(), value.into());
        self
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn channel_as_str_matches_all_variants() {
        let channels = [
            NotificationChannel::Slack,
            NotificationChannel::Telegram,
            NotificationChannel::Discord,
            NotificationChannel::Email,
            NotificationChannel::Gotify,
            NotificationChannel::Ntfy,
            NotificationChannel::Webhook,
            NotificationChannel::Resend,
            NotificationChannel::Mattermost,
            NotificationChannel::Lark,
            NotificationChannel::Teams,
            NotificationChannel::Pushover,
        ];
        // Verify all 12 channels produce non-empty strings
        for ch in &channels {
            assert_ne!(ch.as_str(), "");
            assert_eq!(ch.to_string(), ch.as_str());
        }
        assert_eq!(channels.len(), 12);
    }

    #[test]
    fn channel_serialization_roundtrip() {
        for variant in [
            NotificationChannel::Slack,
            NotificationChannel::Discord,
            NotificationChannel::Teams,
            NotificationChannel::Pushover,
        ] {
            let json = serde_json::to_string(&variant).unwrap();
            let parsed: NotificationChannel = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, variant);
        }
    }

    #[test]
    fn notification_event_labels_are_non_empty() {
        let events = [
            NotificationEvent::AppDeploy,
            NotificationEvent::AppBuildError,
            NotificationEvent::DatabaseBackup,
            NotificationEvent::VolumeBackup,
            NotificationEvent::ServerBackup,
            NotificationEvent::ServerRestart,
            NotificationEvent::DockerCleanup,
            NotificationEvent::ServerThreshold,
        ];
        assert_eq!(events.len(), 8);
        for ev in &events {
            assert_ne!(ev.label(), "");
            assert_ne!(ev.as_str(), "");
        }
    }

    #[test]
    fn notification_message_builder() {
        let msg = NotificationMessage::new("Title", "Body text")
            .severity(Severity::Error)
            .url("https://example.com")
            .field("key1", "value1");

        assert_eq!(msg.title, "Title");
        assert_eq!(msg.body, "Body text");
        assert_eq!(msg.severity, Severity::Error);
        assert_eq!(msg.url.as_deref(), Some("https://example.com"));
        assert_eq!(msg.fields.get("key1").unwrap(), "value1");
    }

    #[test]
    fn notification_message_default_severity_is_info() {
        let msg = NotificationMessage::new("Test", "Test body");
        assert_eq!(msg.severity, Severity::Info);
        assert!(msg.url.is_none());
        assert!(msg.fields.is_empty());
    }

    #[test]
    fn severity_variants_exist() {
        let _ = Severity::Info;
        let _ = Severity::Warn;
        let _ = Severity::Error;
        assert_ne!(Severity::Info, Severity::Warn);
        assert_ne!(Severity::Warn, Severity::Error);
    }

    #[test]
    fn severity_default_is_info() {
        assert_eq!(Severity::default(), Severity::Info);
    }
}
