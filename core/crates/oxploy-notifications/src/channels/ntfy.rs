//! ntfy.sh push notification sender.

#![allow(clippy::unnecessary_literal_bound, clippy::format_push_string)]

use crate::channels::NotificationSender;
use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// ntfy push notification sender.
#[derive(Debug)]
pub struct NtfySender {
    client: reqwest::Client,
    server_url: String,
    topic: String,
    access_token: Option<String>,
    priority: i32,
}

impl NtfySender {
    /// Create a new ntfy sender.
    ///
    /// # Errors
    ///
    /// Returns an error if `server_url` or `topic` is empty.
    pub fn new(
        client: reqwest::Client,
        server_url: impl Into<String>,
        topic: impl Into<String>,
        access_token: Option<impl Into<String>>,
        priority: i32,
    ) -> Result<Self, NotificationError> {
        let server_url = server_url.into();
        let topic = topic.into();
        let access_token = access_token.map(Into::into);
        if server_url.is_empty() {
            return Err(NotificationError::config("ntfy", "server URL is required"));
        }
        if topic.is_empty() {
            return Err(NotificationError::config("ntfy", "topic is required"));
        }
        check_outbound_url("ntfy", &server_url)?;
        Ok(Self { client, server_url, topic, access_token, priority })
    }

    /// Build the plain-text body posted to the ntfy topic for `message`:
    /// the message body followed by its fields, one per line.
    #[must_use]
    pub fn build_body(message: &NotificationMessage) -> String {
        let mut body = message.body.clone();

        if !message.fields.is_empty() {
            body.push_str("\n\n");
            for (key, value) in &message.fields {
                body.push_str(&format!("{key}: {value}\n"));
            }
        }

        body
    }

    /// Build the `X-Title` header value posted to the ntfy topic.
    #[must_use]
    pub fn build_title_header(message: &NotificationMessage) -> String {
        format!("{} {}", message.severity.emoji(), message.title)
    }
}

#[async_trait::async_trait]
impl NotificationSender for NtfySender {
    fn name(&self) -> &str {
        "ntfy"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let base_url = self.server_url.trim_end_matches('/');
        let url = format!("{base_url}/{}", self.topic);

        let body = Self::build_body(message);

        let mut request = self
            .client
            .post(&url)
            .header("Content-Type", "text/plain")
            .header("X-Priority", self.priority.to_string())
            .header("X-Title", Self::build_title_header(message));

        if let Some(token) = &self.access_token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }

        if let Some(url_link) = &message.url {
            request = request.header("X-Click", url_link);
        }

        let response = request
            .body(body)
            .send()
            .await
            .map_err(|e| NotificationError::send("ntfy", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let resp_body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("ntfy", status, resp_body));
        }

        Ok(())
    }
}
