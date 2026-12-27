//! Slack webhook notification sender.

#![allow(clippy::unnecessary_literal_bound)]

use crate::channels::NotificationSender;
use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;
use serde_json::json;

/// Slack incoming webhook sender.
#[derive(Debug)]
pub struct SlackSender {
    client: reqwest::Client,
    webhook_url: String,
    channel: Option<String>,
}

impl SlackSender {
    /// Create a new Slack sender.
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn new(
        client: reqwest::Client,
        webhook_url: impl Into<String>,
        channel: Option<impl Into<String>>,
    ) -> Result<Self, NotificationError> {
        let webhook_url = webhook_url.into();
        let channel = channel.map(Into::into);
        if webhook_url.is_empty() {
            return Err(NotificationError::config("slack", "webhook URL is required"));
        }
        check_outbound_url("slack", &webhook_url)?;
        Ok(Self { client, webhook_url, channel })
    }

    /// Build the Slack webhook payload for `message`.
    #[must_use]
    pub fn build_payload(&self, message: &NotificationMessage) -> serde_json::Value {
        let mut payload = json!({
            "text": format!("{} {}", message.severity.emoji(), message.title),
            "blocks": [
                {
                    "type": "header",
                    "text": {
                        "type": "plain_text",
                        "text": format!("{} {}", message.severity.emoji(), message.title),
                        "emoji": true,
                    }
                },
                {
                    "type": "section",
                    "text": {
                        "type": "mrkdwn",
                        "text": message.body,
                    }
                }
            ],
        });

        // Add optional fields
        if !message.fields.is_empty() {
            let fields: Vec<serde_json::Value> = message
                .fields
                .iter()
                .map(|(k, v)| {
                    json!({
                        "type": "mrkdwn",
                        "text": format!("*{}*: {}", k, v),
                    })
                })
                .collect();

            if let Some(blocks) = payload.get_mut("blocks").and_then(|b| b.as_array_mut()) {
                blocks.push(json!({
                    "type": "section",
                    "fields": fields,
                }));
            }
        }

        // Add optional URL
        if let Some(url) = &message.url
            && let Some(blocks) = payload.get_mut("blocks").and_then(|b| b.as_array_mut())
        {
            blocks.push(json!({
                "type": "actions",
                "elements": [{
                    "type": "button",
                    "text": {
                        "type": "plain_text",
                        "text": "View Details",
                    },
                    "url": url,
                }],
            }));
        }

        // Override channel if specified
        if let Some(channel) = &self.channel {
            payload.as_object_mut().map(|o| o.insert("channel".to_string(), json!(channel)));
        }

        payload
    }
}

#[async_trait::async_trait]
impl NotificationSender for SlackSender {
    fn name(&self) -> &str {
        "slack"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = self.build_payload(message);

        let response = self
            .client
            .post(&self.webhook_url)
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("slack", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("slack", status, body));
        }

        Ok(())
    }
}
