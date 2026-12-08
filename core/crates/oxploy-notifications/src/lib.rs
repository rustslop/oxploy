#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

//! Notification dispatch to multiple channels.
//!
//! This crate provides a unified interface for sending notifications through
//! various channels: Slack, Telegram, Discord, Email (SMTP), Gotify, ntfy,
//! and generic webhooks.

pub mod channels;
pub mod dispatcher;
pub mod error;
pub mod fanout;
pub mod templates;
pub mod throttle;
pub mod types;

pub use channels::{
    DiscordSender, EmailConfig, EmailSender, GotifySender, LarkSender, MattermostSender,
    NotificationSender, NtfySender, PushoverSender, ResendSender, SlackSender, TeamsSender,
    TelegramSender, WebhookSender,
};
pub use dispatcher::NotificationDispatcher;
pub use error::NotificationError;
pub use fanout::{
    FanoutReport, app_build_error_message, app_deploy_message, database_backup_message,
    dispatch_event, docker_cleanup_message, event_enabled, image_update_message,
    proxy_recovered_message, recovery_message, server_backup_message, server_restart_message,
    server_threshold_message, server_threshold_recovered_message, volume_backup_message,
};
pub use templates::{EmailRenderer, EmailTemplate};
pub use throttle::{
    AlertKey, AlertState, DEFAULT_REALERT_INTERVAL, SendReason, ThrottleOutcome, ThrottlePolicy,
    ThrottleRecord, dispatch_firing, dispatch_firing_at, dispatch_recovery, dispatch_recovery_at,
    notify_firing, notify_recovery,
};
pub use types::{NotificationChannel, NotificationEvent, NotificationMessage, Severity};
