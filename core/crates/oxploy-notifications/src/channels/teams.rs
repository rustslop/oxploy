//! Microsoft Teams Workflows webhook sender using Adaptive Card v1.4 (NTF-024).
//!
//! Microsoft retired Office 365 Connector `MessageCard` webhooks in favor of
//! Teams Workflows incoming webhooks, which require an Adaptive Card attachment
//! (`contentType: "application/vnd.microsoft.card.adaptive"`).

use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::{NotificationMessage, Severity};

/// Sends notifications to Microsoft Teams via a Workflows incoming webhook.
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
        let webhook_url = webhook_url.into().trim().to_owned();
        if webhook_url.is_empty() {
            return Err(NotificationError::config("teams", "webhook URL is required"));
        }
        check_outbound_url("teams", &webhook_url)?;
        Ok(Self { client, webhook_url })
    }

    /// Build the Microsoft Teams Workflows Adaptive Card v1.4 webhook payload
    /// for `message`.
    #[must_use]
    pub fn build_payload(message: &NotificationMessage) -> serde_json::Value {
        let title_color = match message.severity {
            Severity::Info => "Accent",
            Severity::Warn => "Warning",
            Severity::Error => "Attention",
        };

        let mut body = vec![serde_json::json!({
            "type": "TextBlock",
            "text": format!("{} {}", message.severity.emoji(), message.title),
            "size": "Medium",
            "weight": "Bolder",
            "color": title_color,
            "wrap": true,
        })];

        if !message.body.is_empty() {
            body.push(serde_json::json!({
                "type": "TextBlock",
                "text": message.body,
                "wrap": true,
            }));
        }

        if !message.fields.is_empty() {
            let facts: Vec<serde_json::Value> = message
                .fields
                .iter()
                .map(|(k, v)| serde_json::json!({ "title": k, "value": v }))
                .collect();
            body.push(serde_json::json!({
                "type": "FactSet",
                "facts": facts,
            }));
        }

        let mut card = serde_json::json!({
            "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
            "type": "AdaptiveCard",
            "version": "1.4",
            "body": body,
        });

        if let Some(url) = message.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            card["actions"] = serde_json::json!([{
                "type": "Action.OpenUrl",
                "title": "View Details",
                "url": url,
            }]);
        }

        serde_json::json!({
            "type": "message",
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive",
                "contentUrl": serde_json::Value::Null,
                "content": card,
            }],
        })
    }
}

#[async_trait::async_trait]
impl super::NotificationSender for TeamsSender {
    fn name(&self) -> &'static str {
        "teams"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = Self::build_payload(message);

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("teams", e.to_string()))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = crate::channels::read_reply(resp).await;
            return Err(NotificationError::http("teams", status, body));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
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

    #[test]
    fn payload_snapshot_matches_workflows_adaptive_card_format() {
        // Documented Workflows format: an Adaptive Card v1.4 attachment
        // (contentType application/vnd.microsoft.card.adaptive), not the
        // retired Office 365 MessageCard (NTF-024).
        let msg = NotificationMessage::new("Deploy Finished", "app web deployed")
            .severity(crate::types::Severity::Warn)
            .url("https://example.com/d/1")
            .field("app", "web")
            .field("status", "done");
        assert_eq!(
            TeamsSender::build_payload(&msg),
            serde_json::json!({
                "type": "message",
                "attachments": [{
                    "contentType": "application/vnd.microsoft.card.adaptive",
                    "contentUrl": null,
                    "content": {
                        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                        "type": "AdaptiveCard",
                        "version": "1.4",
                        "body": [
                            {
                                "type": "TextBlock",
                                "text": "⚠️ Deploy Finished",
                                "size": "Medium",
                                "weight": "Bolder",
                                "color": "Warning",
                                "wrap": true,
                            },
                            { "type": "TextBlock", "text": "app web deployed", "wrap": true },
                            {
                                "type": "FactSet",
                                "facts": [
                                    { "title": "app", "value": "web" },
                                    { "title": "status", "value": "done" },
                                ],
                            },
                        ],
                        "actions": [{
                            "type": "Action.OpenUrl",
                            "title": "View Details",
                            "url": "https://example.com/d/1",
                        }],
                    },
                }],
            })
        );
    }
}
