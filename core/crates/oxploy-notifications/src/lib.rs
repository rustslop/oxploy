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
pub mod templates;
pub mod types;

pub use channels::{
    DiscordSender, EmailConfig, EmailSender, GotifySender, NotificationSender, NtfySender,
    SlackSender, TelegramSender, WebhookSender,
};
pub use dispatcher::NotificationDispatcher;
pub use error::NotificationError;
pub use templates::{EmailRenderer, EmailTemplate};
pub use types::{NotificationChannel, NotificationEvent, NotificationMessage, Severity};
