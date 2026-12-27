//! Mattermost incoming-webhook sender with the native payload format (NTF-024).
//!
//! Per the Mattermost Incoming Webhooks documentation
//! (`https://docs.mattermost.com/developers/integrate/webhooks/incoming`),
//! incoming webhooks accept a JSON object with `text` (Markdown using
//! `**bold**` and pipe tables with header + separator rows) and optional
//! `channel` (channel URL slug such as `town-square`, or `@username` for a
//! direct message) and `username` overrides. Empty overrides are omitted so
//! Mattermost does not reject the post with "Couldn't find the channel".

use std::fmt::Write as _;

use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Sends notifications to Mattermost via an incoming webhook.
#[derive(Debug)]
pub struct MattermostSender {
    client: reqwest::Client,
    webhook_url: String,
    channel: Option<String>,
    username: Option<String>,
}

/// Normalize a Mattermost channel override to a channel URL slug or `@username`
/// direct-message target, omitting empty or whitespace-only values.
fn normalize_channel(raw: impl Into<String>) -> Option<String> {
    let trimmed = raw.into();
    let trimmed = trimmed.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('@') {
        return Some(trimmed.to_owned());
    }
    let slug = trimmed.trim_start_matches('#').trim();
    if slug.is_empty() { None } else { Some(slug.to_owned()) }
}

/// Trim an optional override and drop empty/whitespace-only strings.
fn normalize_optional(raw: impl Into<String>) -> Option<String> {
    let trimmed = raw.into();
    let trimmed = trimmed.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_owned()) }
}

/// Escape characters that would break a Mattermost Markdown pipe table cell.
fn escape_table_cell(value: &str) -> String {
    value.replace('|', r"\|").replace("\r\n", "<br>").replace('\n', "<br>")
}

impl MattermostSender {
    /// Create a new Mattermost sender.
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn new(
        client: reqwest::Client,
        webhook_url: impl Into<String>,
        channel: Option<impl Into<String>>,
        username: Option<impl Into<String>>,
    ) -> Result<Self, NotificationError> {
        let webhook_url = webhook_url.into().trim().to_owned();
        if webhook_url.is_empty() {
            return Err(NotificationError::config("mattermost", "webhook URL is required"));
        }
        check_outbound_url("mattermost", &webhook_url)?;
        Ok(Self {
            client,
            webhook_url,
            channel: channel.and_then(normalize_channel),
            username: username.and_then(normalize_optional),
        })
    }

    /// Build the Mattermost incoming-webhook JSON payload for `message`.
    #[must_use]
    pub fn build_payload(&self, message: &NotificationMessage) -> serde_json::Value {
        let mut text = format!("**{} {}**", message.severity.emoji(), message.title);

        if !message.body.is_empty() {
            let _ = write!(text, "\n\n{}", message.body);
        }

        if !message.fields.is_empty() {
            text.push_str("\n\n| Field | Value |\n| --- | --- |");
            for (key, value) in &message.fields {
                let _ =
                    write!(text, "\n| {} | {} |", escape_table_cell(key), escape_table_cell(value));
            }
        }

        if let Some(url) = message.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            let _ = write!(text, "\n\n[View Details]({url})");
        }

        let mut payload = serde_json::Map::new();
        payload.insert("text".to_owned(), serde_json::Value::String(text));
        if let Some(channel) = &self.channel {
            payload.insert("channel".to_owned(), serde_json::Value::String(channel.clone()));
        }
        if let Some(username) = &self.username {
            payload.insert("username".to_owned(), serde_json::Value::String(username.clone()));
        }
        serde_json::Value::Object(payload)
    }
}

#[async_trait::async_trait]
impl super::NotificationSender for MattermostSender {
    fn name(&self) -> &'static str {
        "mattermost"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = self.build_payload(message);

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("mattermost", e.to_string()))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = crate::channels::read_reply(resp).await;
            return Err(NotificationError::http("mattermost", status, body));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::channels::NotificationSender as _;
    use crate::types::Severity;

    fn message() -> NotificationMessage {
        NotificationMessage::new("Deploy", "app deployed")
            .severity(Severity::Info)
            .field("app", "web")
    }

    #[test]
    fn empty_webhook_url_rejected() {
        let err = MattermostSender::new(reqwest::Client::new(), "", None::<String>, None::<String>)
            .unwrap_err();
        assert!(err.to_string().contains("webhook URL"));
    }

    #[test]
    fn sender_name_is_mattermost() {
        let sender = MattermostSender::new(
            reqwest::Client::new(),
            "https://mm/hook",
            None::<String>,
            None::<String>,
        )
        .unwrap();
        assert_eq!(sender.name(), "mattermost");
    }

    #[tokio::test]
    async fn send_reports_http_errors() {
        // unroutable URL — must surface an error, not panic
        let sender = MattermostSender::new(
            reqwest::Client::new(),
            "http://127.0.0.1:1/hook",
            None::<String>,
            None::<String>,
        )
        .unwrap();
        assert!(sender.send(&message()).await.is_err());
    }

    fn snapshot_message() -> NotificationMessage {
        NotificationMessage::new("Deploy Finished", "app web deployed")
            .severity(Severity::Warn)
            .url("https://example.com/d/1")
            .field("app", "web")
            .field("status", "done")
    }

    #[test]
    fn payload_snapshot_matches_documented_incoming_webhook_format() {
        // Documented format: Markdown text with bold title, a pipe table
        // (header + separator rows) for fields, a Markdown link, and the
        // channel slug / username overrides (NTF-024).
        let sender = MattermostSender::new(
            reqwest::Client::new(),
            "https://mm.example/hook",
            Some("#ops-alerts"),
            Some(" oxploy-bot "),
        )
        .unwrap();
        assert_eq!(
            sender.build_payload(&snapshot_message()),
            serde_json::json!({
                "text": "**⚠️ Deploy Finished**\n\napp web deployed\n\n| Field | Value |\n| --- | --- |\n| app | web |\n| status | done |\n\n[View Details](https://example.com/d/1)",
                "channel": "ops-alerts",
                "username": "oxploy-bot",
            })
        );
    }

    #[test]
    fn payload_escapes_pipe_tables_and_omits_empty_overrides() {
        let sender = MattermostSender::new(
            reqwest::Client::new(),
            "https://mm.example/hook",
            Some("   "),
            Some(""),
        )
        .unwrap();
        let msg = NotificationMessage::new("T", "B").field("a|b", "x|y\nz");
        let payload = sender.build_payload(&msg);
        assert!(payload.get("channel").is_none());
        assert!(payload.get("username").is_none());
        let text = payload["text"].as_str().unwrap();
        assert!(text.contains("a\\|b"), "pipe in a key is escaped: {text}");
        assert!(text.contains("x\\|y<br>z"), "pipe and newline in a value are escaped: {text}");
    }
}
