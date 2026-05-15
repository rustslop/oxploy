//! Telegram Bot API notification sender.

#![allow(clippy::unnecessary_literal_bound, clippy::format_push_string)]

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Telegram Bot API sender.
#[derive(Debug)]
pub struct TelegramSender {
    client: reqwest::Client,
    base_url: String,
    bot_token: String,
    chat_id: String,
    message_thread_id: Option<String>,
}

/// Default Telegram Bot API base URL.
const TELEGRAM_API_BASE: &str = "https://api.telegram.org";

impl TelegramSender {
    /// Create a new Telegram sender.
    ///
    /// # Errors
    ///
    /// Returns an error if `bot_token` or `chat_id` is empty.
    pub fn new(
        client: reqwest::Client,
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        message_thread_id: Option<impl Into<String>>,
    ) -> Result<Self, NotificationError> {
        Self::with_base_url(client, TELEGRAM_API_BASE, bot_token, chat_id, message_thread_id)
    }

    /// Create a new Telegram sender with a custom base URL (useful for testing).
    pub fn with_base_url(
        client: reqwest::Client,
        base_url: impl Into<String>,
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        message_thread_id: Option<impl Into<String>>,
    ) -> Result<Self, NotificationError> {
        let bot_token = bot_token.into();
        let chat_id = chat_id.into();
        let message_thread_id = message_thread_id.map(Into::into);
        if bot_token.is_empty() {
            return Err(NotificationError::config("telegram", "bot token is required"));
        }
        if chat_id.is_empty() {
            return Err(NotificationError::config("telegram", "chat ID is required"));
        }
        Ok(Self { client, base_url: base_url.into(), bot_token, chat_id, message_thread_id })
    }
}

#[async_trait::async_trait]
impl NotificationSender for TelegramSender {
    fn name(&self) -> &str {
        "telegram"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{base}/bot{}/sendMessage", self.bot_token);

        let mut text =
            format!("<b>{} {}</b>\n\n{}", message.severity.emoji(), message.title, message.body,);

        // Append fields
        if !message.fields.is_empty() {
            text.push_str("\n\n");
            for (key, value) in &message.fields {
                text.push_str(&format!("<b>{key}:</b> {value}\n"));
            }
        }

        let mut payload = serde_json::json!({
            "chat_id": self.chat_id,
            "message_thread_id": self.message_thread_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });

        // Add inline button if URL is present
        if let Some(url) = &message.url {
            payload["reply_markup"] = serde_json::json!({
                "inline_keyboard": [[{
                    "text": "View Details",
                    "url": url,
                }]],
            });
        }

        // Remove null values
        if payload["message_thread_id"].is_null() {
            payload.as_object_mut().map(|o| o.remove("message_thread_id"));
        }

        let response = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("telegram", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(NotificationError::http("telegram", status, body));
        }

        Ok(())
    }
}
