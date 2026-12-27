//! Channel trait and per-channel sender implementations.

mod discord;
mod email;
mod gotify;
mod lark;
mod mattermost;
mod ntfy;
mod pushover;
mod resend;
mod slack;
mod teams;
mod telegram;
mod url_guard;
mod webhook;

pub use discord::DiscordSender;
pub use email::{EmailConfig, EmailSender};
pub use gotify::GotifySender;
pub use lark::LarkSender;
pub use mattermost::MattermostSender;
pub use ntfy::NtfySender;
pub use pushover::PushoverSender;
pub use resend::ResendSender;
pub use slack::SlackSender;
pub use teams::TeamsSender;
pub use telegram::TelegramSender;
pub use webhook::WebhookSender;

use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// The longest reply of an endpoint that is read (NTF-035).
const REPLY_LIMIT: usize = 64 * 1024;

async fn read_reply(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    while body.len() < REPLY_LIMIT {
        let Ok(Some(chunk)) = response.chunk().await else { break };
        let room = REPLY_LIMIT - body.len();
        body.extend_from_slice(chunk.get(..room).unwrap_or(&chunk));
    }
    String::from_utf8_lossy(&body).into_owned()
}

/// Trait that all notification channel senders must implement.
#[async_trait::async_trait]
pub trait NotificationSender: Send + Sync {
    /// Returns the human-readable name of this channel.
    fn name(&self) -> &str;

    /// Send a notification message through this channel.
    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError>;
}
