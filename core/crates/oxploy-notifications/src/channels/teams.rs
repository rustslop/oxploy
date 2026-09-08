//! Microsoft Teams webhook sender using the connector MessageCard format
//! (notifications-git task 7).
//!
//! Maps to: dokploy/packages/server/src/utils/notifications/teams.ts
//!
//! Teams Office 365 connectors expect a MessageCard with sections + facts;
//! posting the generic envelope renders as a bare JSON dump.

use crate::error::NotificationError;
use crate::types::NotificationMessage;

/// Sends notifications to Microsoft Teams via an Office 365 connector.
#[derive(Debug)]
pub struct TeamsSender {
    client: reqwest::Client,
    webhook_url: String,
}

impl TeamsSender {
    /// Create a new Teams sender.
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
            return Err(NotificationError::config("teams", "webhook URL is required"));
        }
        Ok(Self { client, webhook_url })
    }
}

#[async_trait::async_trait]
impl super::NotificationSender for TeamsSender {
    fn name(&self) -> &'static str {
        "teams"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let facts: Vec<serde_json::Value> = message
            .fields
            .iter()
            .map(|(k, v)| serde_json::json!({ "name": k, "value": v }))
            .collect();

        let payload = serde_json::json!({
            "@type": "MessageCard",
            "@context": "https://schema.org/extensions",
            "summary": message.title,
            "themeColor": match message.severity {
                crate::types::Severity::Info => "3498DB",
                crate::types::Severity::Warn => "F39C12",
                crate::types::Severity::Error => "E74C3C",
            },
            "sections": [{
                "activityTitle": format!("{} {}", message.severity.emoji(), message.title),
                "text": message.body,
                "facts": facts,
                "markdown": true,
            }],
            "potentialAction": message.url.as_deref().map_or_else(
                || serde_json::json!([]),
                |u| serde_json::json!([
                    { "@type": "OpenUri", "name": "Open", "targets": [{ "os": "default", "uri": u }] }
                ]),
            ),
        });

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("teams", e.to_string()))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(NotificationError::http("teams", status, body));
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
        assert!(TeamsSender::new(reqwest::Client::new(), "").is_err());
    }

    #[tokio::test]
    async fn send_reports_http_errors() {
        let sender = TeamsSender::new(reqwest::Client::new(), "http://127.0.0.1:1/hook").unwrap();
        let msg = NotificationMessage::new("T", "B");
        assert!(sender.send(&msg).await.is_err());
    }
}
