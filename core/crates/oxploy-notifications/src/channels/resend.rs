//! Resend email notification sender.

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Resend (resend.com) email sender.
pub struct ResendSender {
    client: reqwest::Client,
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
        Self { client, api_key, from_address, to_addresses }
    }
}

impl std::fmt::Debug for ResendSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResendSender")
            .field("from", &self.from_address)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl NotificationSender for ResendSender {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "resend"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let body = serde_json::json!({
            "from": self.from_address,
            "to": self.to_addresses,
            "subject": message.title,
            "html": format!(
                "<h2>{}</h2><p>{}</p><hr><p><em>Severity: {}</em></p>",
                html_escape(&message.title),
                html_escape(&message.body),
                message.severity.as_str(),
            ),
        });

        let response = self
            .client
            .post("https://api.resend.com/emails")
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|e| NotificationError::send("resend", e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(NotificationError::http("resend", status, body));
        }

        Ok(())
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
