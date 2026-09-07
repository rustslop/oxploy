//! Mattermost incoming-webhook sender with the native payload format
//! (notifications-git task 7).
//!
//! Maps to: dokploy/packages/server/src/utils/notifications/mattermost.ts
//!
//! Mattermost incoming webhooks accept
//! `{"text": ..., "channel": ..., "username": ...}` — posting the generic
//! JSON envelope instead renders as an attachment-less message with wrong
//! ownership.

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
        let webhook_url = webhook_url.into();
        if webhook_url.is_empty() {
            return Err(NotificationError::config("mattermost", "webhook URL is required"));
        }
        Ok(Self {
            client,
            webhook_url,
            channel: channel.map(Into::into),
            username: username.map(Into::into),
        })
    }
}

#[async_trait::async_trait]
impl super::NotificationSender for MattermostSender {
    fn name(&self) -> &'static str {
        "mattermost"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let text = format!("{} {}\n{}", message.severity.emoji(), message.title, message.body);

        let mut payload = serde_json::json!({ "text": text });
        if let Some(channel) = &self.channel {
            payload["channel"] = serde_json::Value::String(channel.clone());
        }
        if let Some(username) = &self.username {
            payload["username"] = serde_json::Value::String(username.clone());
        }
        if !message.fields.is_empty() {
            let table: Vec<String> =
                message.fields.iter().map(|(k, v)| format!("| {k} | {v} |")).collect();
            payload["text"] = serde_json::Value::String(format!("{}\n{}", text, table.join("\n")));
        }

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("mattermost", e.to_string()))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(NotificationError::http("mattermost", status, body));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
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
}
