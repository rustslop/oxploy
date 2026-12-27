//! Discord webhook notification sender.

#![allow(clippy::unnecessary_literal_bound)]

use crate::channels::NotificationSender;
use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Discord webhook sender.
#[derive(Debug)]
pub struct DiscordSender {
    client: reqwest::Client,
    webhook_url: String,
}

impl DiscordSender {
    /// Create a new Discord sender.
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
            return Err(NotificationError::config("discord", "webhook URL is required"));
        }
        check_outbound_url("discord", &webhook_url)?;
        Ok(Self { client, webhook_url })
    }

    /// Build the Discord webhook payload (one embed) for `message`.
    #[must_use]
    pub fn build_payload(message: &NotificationMessage) -> serde_json::Value {
        let mut embed = serde_json::json!({
            "title": message.title,
            "description": message.body,
            "color": message.severity.discord_color(),
            "timestamp": chrono::Utc::now().to_rfc3339(),
        });

        // Add fields
        if !message.fields.is_empty() {
            let fields: Vec<serde_json::Value> = message
                .fields
                .iter()
                .map(|(k, v)| {
                    serde_json::json!({
                        "name": k,
                        "value": v,
                        "inline": true,
                    })
                })
                .collect();
            embed["fields"] = serde_json::json!(fields);
        }

        // Add URL
        if let Some(url) = &message.url {
            embed["url"] = serde_json::json!(url);
        }

        serde_json::json!({
            "embeds": [embed],
        })
    }
}

#[async_trait::async_trait]
impl NotificationSender for DiscordSender {
    fn name(&self) -> &str {
        "discord"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = Self::build_payload(message);

        let response = self
            .client
            .post(&self.webhook_url)
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("discord", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("discord", status, body));
        }

        Ok(())
    }
}
