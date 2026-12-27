//! Resend email notification sender.

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Default Resend API endpoint for sending mail.
const RESEND_API_URL: &str = "https://api.resend.com/emails";

/// Resend (resend.com) email sender.
pub struct ResendSender {
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
    from_address: String,
    to_addresses: Vec<String>,
}

impl ResendSender {
    /// Create a new Resend sender.
    pub fn new(
        client: reqwest::Client,
        api_key: String,
        from_address: String,
        to_addresses: Vec<String>,
    ) -> Self {
        Self::with_base_url(client, RESEND_API_URL, api_key, from_address, to_addresses)
    }

    /// Create a new Resend sender posting to base_url instead of the Resend
    /// API (useful for testing against a fake server).
    pub fn with_base_url(
        client: reqwest::Client,
        base_url: impl Into<String>,
        api_key: String,
        from_address: String,
        to_addresses: Vec<String>,
    ) -> Self {
        Self { client, endpoint: base_url.into(), api_key, from_address, to_addresses }
    }

    /// Build the Resend send-email payload for message.
    #[must_use]
    pub fn build_payload(&self, message: &NotificationMessage) -> serde_json::Value {
        serde_json::json!({
            "from": self.from_address,
            "to": self.to_addresses,
            "subject": message.title,
            "html": format!(
                "<h2>{}</h2><p>{}</p><hr><p><em>Severity: {}</em></p>",
                html_escape(&message.title),
                html_escape(&message.body),
                message.severity.as_str(),
            ),
        })
    }
}

impl std::fmt::Debug for ResendSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResendSender").field("from", &self.from_address).finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl NotificationSender for ResendSender {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "resend"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let body = self.build_payload(message);

        let response = self
            .client
            .post(&self.endpoint)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| NotificationError::send("resend", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = crate::channels::read_reply(response).await;
            return Err(NotificationError::http("resend", status, body));
        }

        Ok(())
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
