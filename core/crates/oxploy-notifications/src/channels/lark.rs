//! Lark/Feishu webhook sender with the native interactive-card payload
//! (notifications-git task 7).
//!
//! Maps to: dokploy/packages/server/src/utils/notifications/lark.ts
//!
//! Lark webhooks require `{"msg_type": "interactive", "card": {...}}`;
//! a plain text body is silently dropped by the bot.

use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Sends notifications to Lark/Feishu via a bot webhook.
#[derive(Debug)]
pub struct LarkSender {
    client: reqwest::Client,
    webhook_url: String,
}

impl LarkSender {
    /// Create a new Lark sender.
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn new(
        client: reqwest::Client,
        webhook_url: impl Into<String>,
    ) -> Result<Self, NotificationError> {
        let webhook_url = webhook_url.into();
        if webhook_url.is_empty() {
            return Err(NotificationError::config("lark", "webhook URL is required"));
        }
        Ok(Self { client, webhook_url })
    }
}

#[async_trait::async_trait]
impl super::NotificationSender for LarkSender {
    fn name(&self) -> &'static str {
        "lark"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let mut fields: Vec<serde_json::Value> = Vec::with_capacity(message.fields.len());
        for (k, v) in &message.fields {
            fields.push(serde_json::json!({
                "is_short": true,
                "text": { "tag": "lark_md", "content": format!("**{k}**: {v}") },
            }));
        }
        if let Some(url) = &message.url {
            fields.push(serde_json::json!({
                "is_short": false,
                "text": { "tag": "lark_md", "content": format!("[Open]({url})") },
            }));
        }

        let payload = serde_json::json!({
            "msg_type": "interactive",
            "card": {
                "header": {
                    "title": { "tag": "plain_text", "content": message.title },
                    "template": match message.severity {
                        crate::types::Severity::Info => "blue",
                        crate::types::Severity::Warn => "orange",
                        crate::types::Severity::Error => "red",
                    },
                },
                "elements": [
                    { "tag": "div", "text": { "tag": "lark_md", "content": message.body } },
                    { "tag": "div", "fields": fields },
                ],
            },
        });

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("lark", e.to_string()))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(NotificationError::http("lark", status, body));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::channels::NotificationSender as _;

    #[test]
    fn empty_webhook_url_rejected() {
        assert!(LarkSender::new(reqwest::Client::new(), "").is_err());
    }

    #[tokio::test]
    async fn send_reports_http_errors() {
        let sender = LarkSender::new(reqwest::Client::new(), "http://127.0.0.1:1/hook").unwrap();
        let msg = NotificationMessage::new("T", "B").field("k", "v");
        assert!(sender.send(&msg).await.is_err());
    }
}
