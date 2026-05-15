//! Pushover notification sender.

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Pushover (pushover.net) notification sender.
pub struct PushoverSender {
    client: reqwest::Client,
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
        Self { client, user_key, api_token, priority, retry, expire }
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

        let response = self
            .client
            .post("https://api.pushover.net/1/messages.json")
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| NotificationError::send("pushover", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(NotificationError::http("pushover", status, body));
        }

        Ok(())
    }
}
