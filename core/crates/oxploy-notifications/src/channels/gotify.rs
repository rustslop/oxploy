//! Gotify push notification sender.

#![allow(clippy::unnecessary_literal_bound, clippy::format_push_string)]

use crate::channels::NotificationSender;
use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Gotify push notification sender.
#[derive(Debug)]
pub struct GotifySender {
    client: reqwest::Client,
    server_url: String,
    app_token: String,
    priority: i32,
}

impl GotifySender {
    /// Create a new Gotify sender.
    ///
    /// # Errors
    ///
    /// Returns an error if `server_url` or `app_token` is empty.
    pub fn new(
        client: reqwest::Client,
        server_url: impl Into<String>,
        app_token: impl Into<String>,
        priority: i32,
    ) -> Result<Self, NotificationError> {
        let server_url = server_url.into();
        let app_token = app_token.into();
        if server_url.is_empty() {
            return Err(NotificationError::config("gotify", "server URL is required"));
        }
        if app_token.is_empty() {
            return Err(NotificationError::config("gotify", "app token is required"));
        }
        check_outbound_url("gotify", &server_url)?;
        Ok(Self { client, server_url, app_token, priority })
    }

    /// Build the Gotify `/message` payload for `message`.
    #[must_use]
    pub fn build_payload(&self, message: &NotificationMessage) -> serde_json::Value {
        let mut message_text = message.body.clone();

        if !message.fields.is_empty() {
            message_text.push_str("\n\n");
            for (key, value) in &message.fields {
                message_text.push_str(&format!("{key}: {value}\n"));
            }
        }

        if let Some(url_link) = &message.url {
            message_text.push_str(&format!("\n\n{url_link}"));
        }

        serde_json::json!({
            "title": format!("{} {}", message.severity.emoji(), message.title),
            "message": message_text,
            "priority": self.priority,
            "extras": {
                "client::display": {
                    "contentType": "text/plain",
                },
            },
        })
    }
}

#[async_trait::async_trait]
impl NotificationSender for GotifySender {
    fn name(&self) -> &str {
        "gotify"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        // Trim trailing slash from server URL
        let base_url = self.server_url.trim_end_matches('/');
        let url = format!("{base_url}/message");
        let payload = self.build_payload(message);

        let response = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("X-Gotify-Key", &self.app_token)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("gotify", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("gotify", status, body));
        }

        Ok(())
    }
}
