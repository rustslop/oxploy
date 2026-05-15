//! Channel trait and per-channel sender implementations.

mod discord;
mod email;
mod gotify;
mod ntfy;
mod pushover;
mod resend;
mod slack;
mod telegram;
mod webhook;

pub use discord::DiscordSender;
pub use email::{EmailConfig, EmailSender};
pub use gotify::GotifySender;
pub use ntfy::NtfySender;
pub use pushover::PushoverSender;
pub use resend::ResendSender;
pub use slack::SlackSender;
pub use telegram::TelegramSender;
pub use webhook::WebhookSender;

use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Trait that all notification channel senders must implement.
#[async_trait::async_trait]
pub trait NotificationSender: Send + Sync {
    /// Returns the human-readable name of this channel.
    fn name(&self) -> &str;

    /// Send a notification message through this channel.
    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError>;
}
