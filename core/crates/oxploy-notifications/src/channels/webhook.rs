//! Generic webhook notification sender.

#![allow(clippy::unnecessary_literal_bound)]

use crate::channels::NotificationSender;
use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Generic webhook sender.
#[derive(Debug)]
pub struct WebhookSender {
    client: reqwest::Client,
    endpoint: String,
    headers: std::collections::BTreeMap<String, String>,
}

impl WebhookSender {
    /// Create a new generic webhook sender.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint URL is empty.
    pub fn new(
        client: reqwest::Client,
        endpoint: impl Into<String>,
        headers: std::collections::BTreeMap<String, String>,
    ) -> Result<Self, NotificationError> {
        let endpoint = endpoint.into();
        if endpoint.is_empty() {
            return Err(NotificationError::config("webhook", "endpoint URL is required"));
        }
        check_outbound_url("webhook", &endpoint)?;
        Ok(Self { client, endpoint, headers })
    }

    /// Build the generic-webhook JSON payload for `message`.
    #[must_use]
    pub fn build_payload(message: &NotificationMessage) -> serde_json::Value {
        let mut payload = serde_json::json!({
            "title": message.title,
            "body": message.body,
            "severity": message.severity.as_str(),
            "timestamp": chrono::Utc::now().to_rfc3339(),
        });

        if let Some(url) = &message.url {
            payload["url"] = serde_json::json!(url);
        }

        if !message.fields.is_empty() {
            payload["fields"] = serde_json::json!(message.fields);
        }

        payload
    }
}

#[async_trait::async_trait]
impl NotificationSender for WebhookSender {
    fn name(&self) -> &str {
        "webhook"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = Self::build_payload(message);

        let mut request =
            self.client.post(&self.endpoint).header("Content-Type", "application/json");

        // Add custom headers
        for (key, value) in &self.headers {
            request = request.header(key.as_str(), value.as_str());
        }

        let response = request
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("webhook", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("webhook", status, body));
        }

        Ok(())
    }
}
