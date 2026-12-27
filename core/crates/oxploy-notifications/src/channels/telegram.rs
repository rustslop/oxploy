//! Telegram Bot API notification sender with per-event forum topic routing (NTF-026).

#![allow(clippy::unnecessary_literal_bound, clippy::format_push_string)]

use std::collections::BTreeMap;

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::{NotificationEvent, NotificationMessage};

/// Telegram Bot API sender.
///
/// Supports a default `message_thread_id` plus optional per-event overrides
/// (`event_thread_ids`) for routing individual notification events into
/// separate Telegram supergroup forum topics.
#[derive(Debug)]
pub struct TelegramSender {
    client: reqwest::Client,
    base_url: String,
    bot_token: String,
    chat_id: String,
    message_thread_id: Option<String>,
    event_thread_ids: BTreeMap<NotificationEvent, String>,
}

/// Default Telegram Bot API base URL.
const TELEGRAM_API_BASE: &str = "https://api.telegram.org";

/// The environment variable a self-hosted Telegram Bot API server (or a
/// stand-in for one in tests) is named through, as the cloud providers name
/// theirs: where it is set and not empty, bots are reached under it instead
/// of the Telegram host.
pub const TELEGRAM_API_BASE_ENV: &str = "OXPLOY_TELEGRAM_API_BASE";

/// The base URL a sender is made with: the environment's where it names one.
fn base_from_env(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(base) if !base.is_empty() => base.trim_end_matches('/').to_owned(),
        _ => TELEGRAM_API_BASE.to_owned(),
    }
}

/// Trim an optional thread ID and discard empty/whitespace-only values.
fn normalize_thread_id(raw: impl Into<String>) -> Option<String> {
    let value = raw.into();
    let trimmed = value.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_owned()) }
}

/// Escape characters that carry special meaning in Telegram HTML `parse_mode`.
fn escape_html(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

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
        let base = base_from_env(std::env::var(TELEGRAM_API_BASE_ENV).ok().as_deref());
        Self::with_base_url(client, base, bot_token, chat_id, message_thread_id)
    }

    /// Create a new Telegram sender with a custom base URL (useful for testing).
    pub fn with_base_url(
        client: reqwest::Client,
        base_url: impl Into<String>,
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        message_thread_id: Option<impl Into<String>>,
    ) -> Result<Self, NotificationError> {
        let bot_token = bot_token.into().trim().to_owned();
        let chat_id = chat_id.into().trim().to_owned();
        let message_thread_id = message_thread_id.and_then(normalize_thread_id);
        if bot_token.is_empty() {
            return Err(NotificationError::config("telegram", "bot token is required"));
        }
        if chat_id.is_empty() {
            return Err(NotificationError::config("telegram", "chat ID is required"));
        }
        Ok(Self {
            client,
            base_url: base_url.into(),
            bot_token,
            chat_id,
            message_thread_id,
            event_thread_ids: BTreeMap::new(),
        })
    }

    /// Configure per-event Telegram topic/thread IDs (NTF-026).
    ///
    /// Whitespace is trimmed and empty values are dropped so blank entries fall
    /// back to the channel's default `message_thread_id`.
    #[must_use]
    pub fn with_event_thread_ids(
        mut self,
        event_thread_ids: BTreeMap<NotificationEvent, String>,
    ) -> Self {
        self.event_thread_ids = event_thread_ids
            .into_iter()
            .filter_map(|(event, id)| normalize_thread_id(id).map(|clean| (event, clean)))
            .collect();
        self
    }

    /// Configure a single per-event Telegram topic/thread ID override (NTF-026).
    #[must_use]
    pub fn with_event_thread_id(
        mut self,
        event: NotificationEvent,
        thread_id: impl Into<String>,
    ) -> Self {
        if let Some(clean) = normalize_thread_id(thread_id) {
            self.event_thread_ids.insert(event, clean);
        } else {
            self.event_thread_ids.remove(&event);
        }
        self
    }

    /// Parse stored JSON per-event thread IDs (`{"app_deploy": "42", ...}`).
    ///
    /// Unknown event names and blank values are skipped rather than failing
    /// dispatch so stale rows cannot break live alerting.
    #[must_use]
    pub fn parse_event_thread_ids(
        value: Option<&serde_json::Value>,
    ) -> BTreeMap<NotificationEvent, String> {
        let Some(obj) = value.and_then(serde_json::Value::as_object) else {
            return BTreeMap::new();
        };
        let mut parsed = BTreeMap::new();
        for (key, val) in obj {
            let Some(event) = NotificationEvent::parse(key) else {
                continue;
            };
            let raw = match val {
                serde_json::Value::String(s) => Some(s.as_str().to_owned()),
                serde_json::Value::Number(n) => n.as_i64().map(|id| id.to_string()),
                _ => None,
            };
            if let Some(clean) = raw.and_then(normalize_thread_id) {
                parsed.insert(event, clean);
            }
        }
        parsed
    }

    /// Resolve the `message_thread_id` to send for `event`, falling back to
    /// the channel's default `message_thread_id`.
    #[must_use]
    pub fn resolve_thread_id(&self, event: Option<NotificationEvent>) -> Option<&str> {
        event
            .and_then(|ev| self.event_thread_ids.get(&ev).map(String::as_str))
            .or(self.message_thread_id.as_deref())
    }

    /// Build the Telegram Bot API `sendMessage` JSON payload for `message`.
    ///
    /// When `event` is `None`, checks `message.fields["event"]` for a catalog
    /// event name before falling back to the channel's default thread ID.
    #[must_use]
    pub fn build_payload(
        &self,
        message: &NotificationMessage,
        event: Option<NotificationEvent>,
    ) -> serde_json::Value {
        let effective_event =
            event.or_else(|| message.fields.get("event").and_then(|s| NotificationEvent::parse(s)));

        let mut text = format!(
            "<b>{} {}</b>\n\n{}",
            message.severity.emoji(),
            escape_html(&message.title),
            escape_html(&message.body),
        );

        if !message.fields.is_empty() {
            text.push_str("\n\n");
            for (key, value) in &message.fields {
                text.push_str(&format!("<b>{}:</b> {}\n", escape_html(key), escape_html(value)));
            }
        }

        let mut payload = serde_json::json!({
            "chat_id": self.chat_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });

        if let Some(thread_id) = self.resolve_thread_id(effective_event) {
            payload["message_thread_id"] = serde_json::Value::String(thread_id.to_owned());
        }

        if let Some(url) = message.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            payload["reply_markup"] = serde_json::json!({
                "inline_keyboard": [[{
                    "text": "View Details",
                    "url": url,
                }]],
            });
        }

        payload
    }

    /// Send `message` to Telegram, routing to the thread configured for `event`
    /// when present or falling back to `message.fields["event"]` / default thread.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or Telegram rejects the message.
    pub async fn send_for_event(
        &self,
        event: Option<NotificationEvent>,
        message: &NotificationMessage,
    ) -> Result<(), NotificationError> {
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{base}/bot{}/sendMessage", self.bot_token);
        let payload = self.build_payload(message, event);

        let response = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("telegram", e.to_string()))?;

        let status = response.status().as_u16();
        let body = crate::channels::read_reply(response).await;
        if !(200..300).contains(&status) {
            return Err(NotificationError::http("telegram", status, body));
        }

        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body)
            && json.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
        {
            let desc = json
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Telegram API returned ok=false");
            return Err(NotificationError::send("telegram", desc.to_owned()));
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl NotificationSender for TelegramSender {
    fn name(&self) -> &str {
        "telegram"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        self.send_for_event(None, message).await
    }
}

#[cfg(test)]
mod tests {
    use super::base_from_env;

    #[test]
    fn base_url_falls_back_to_telegram_without_the_env() {
        assert_eq!(base_from_env(None), "https://api.telegram.org");
        assert_eq!(base_from_env(Some("")), "https://api.telegram.org");
        assert_eq!(base_from_env(Some("  ")), "https://api.telegram.org");
        assert_eq!(base_from_env(Some("http://127.0.0.1:8443/")), "http://127.0.0.1:8443");
        assert_eq!(base_from_env(Some(" http://bot.local:8080 ")), "http://bot.local:8080");
    }
}
