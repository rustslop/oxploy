//! Pushover notification sender.

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Default Pushover API endpoint (the messages POST target).
const PUSHOVER_API_URL: &str = "https://api.pushover.net/1/messages.json";

/// Pushover (pushover.net) notification sender.
pub struct PushoverSender {
    client: reqwest::Client,
    endpoint: String,
    user_key: String,
    api_token: String,
    priority: i32,
    retry: Option<i32>,
    expire: Option<i32>,
}

impl PushoverSender {
    /// Create a new Pushover sender.
    pub fn new(
        client: reqwest::Client,
        user_key: String,
        api_token: String,
        priority: i32,
        retry: Option<i32>,
        expire: Option<i32>,
    ) -> Self {
        Self::with_base_url(client, PUSHOVER_API_URL, user_key, api_token, priority, retry, expire)
    }

    /// Create a new Pushover sender posting to base_url instead of the
    /// Pushover API (useful for testing against a fake server).
    pub fn with_base_url(
        client: reqwest::Client,
        base_url: impl Into<String>,
        user_key: String,
        api_token: String,
        priority: i32,
        retry: Option<i32>,
        expire: Option<i32>,
    ) -> Self {
        Self { client, endpoint: base_url.into(), user_key, api_token, priority, retry, expire }
    }

    /// Build the Pushover message payload for message.
    #[must_use]
    pub fn build_payload(&self, message: &NotificationMessage) -> serde_json::Value {
        let mut body = serde_json::json!({
            "user": self.user_key,
            "token": self.api_token,
            "title": message.title,
            "message": message.body,
            "priority": self.priority,
        });

        if let Some(url) = &message.url {
            body["url"] = serde_json::json!(url);
        }

        // Emergency priority (2) requires retry and expire.
        if self.priority == 2 {
            body["retry"] = serde_json::json!(self.retry.unwrap_or(60));
            body["expire"] = serde_json::json!(self.expire.unwrap_or(3600));
        }

        body
    }
}

impl std::fmt::Debug for PushoverSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushoverSender").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl NotificationSender for PushoverSender {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "pushover"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let body = self.build_payload(message);

        let response = self
            .client
            .post(&self.endpoint)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| NotificationError::send("pushover", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("pushover", status, body));
        }

        Ok(())
    }
}
