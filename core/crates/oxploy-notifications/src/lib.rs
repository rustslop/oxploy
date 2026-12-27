#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

//! Notification dispatch to multiple channels.
//!
//! This crate provides a unified interface for sending notifications through
//! various channels: Slack, Telegram, Discord, Email (SMTP), Gotify, ntfy,
//! and generic webhooks.

pub mod alert_history;
pub mod channels;
pub mod digest;
pub mod dispatcher;
pub mod error;
pub mod fanout;
pub mod routing;
mod scope;
pub mod secrets;
pub mod templates;
pub mod throttle;
pub mod types;

pub use alert_history::{
    AlertHistoryPage, AlertHistoryState, AlertListFilter, AlertRecord, close_alert, close_alert_at,
    get_alert, list_alerts, record_alert, record_alert_at,
};
pub use channels::{
    DiscordSender, EmailConfig, EmailSender, GotifySender, LarkSender, MattermostSender,
    NotificationSender, NtfySender, PushoverSender, ResendSender, SlackSender, TeamsSender,
    TelegramSender, WebhookSender,
};
pub use digest::{
    DEFAULT_WEEKLY_DIGEST_CRON, DIGEST_SETTINGS_ID, DigestAlertsSummary, DigestBackupsSummary,
    DigestDeploymentsSummary, DigestDispatchResult, DigestServersSummary, DigestSettings,
    WeeklyDigest, build_weekly_digest, get_or_init_settings as get_or_init_digest_settings,
    normalize_and_validate_cron as normalize_and_validate_digest_cron, send_weekly_digest,
    send_weekly_digest_at, update_settings as update_digest_settings, weekly_digest_message,
};
pub use dispatcher::NotificationDispatcher;
pub use error::NotificationError;
pub use fanout::{
    FanoutReport, app_build_error_message, app_deploy_message, database_backup_message,
    dispatch_event, docker_cleanup_message, event_enabled, image_update_message,
    proxy_recovered_message, recovery_message, server_backup_message, server_restart_message,
    server_threshold_message, server_threshold_recovered_message, swarm_recovered_message,
    swarm_unhealthy_message, version_matched_message, version_mismatch_message,
    volume_backup_message,
};
pub use routing::{
    CreateRouteInput, EventRoutingCoverage, NotificationRouteRecord, RoutingCoverageReport,
    UpdateRouteInput, coverage_report, create_route, delete_route, get_route, list_routes,
    resolve_target_channels, severity_in_range, update_route,
};
pub use templates::{EmailRenderer, EmailTemplate};
pub use throttle::{
    AlertKey, AlertState, DEFAULT_REALERT_INTERVAL, SendReason, ThrottleOutcome, ThrottlePolicy,
    ThrottleRecord, dispatch_firing, dispatch_firing_at, dispatch_recovery, dispatch_recovery_at,
    notify_firing, notify_recovery,
};
pub use types::{NotificationChannel, NotificationEvent, NotificationMessage, Severity};
