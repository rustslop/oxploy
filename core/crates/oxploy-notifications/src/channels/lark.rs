//! Lark/Feishu custom-bot webhook sender using Card JSON 2.0 (NTF-024).
//!
//! Per the Lark/Feishu Card JSON 2.0 specification
//! (`https://open.larksuite.com/document/uAjLw4CM/ukzMukzMukzM/feishu-cards/card-json-v2-structure`),
//! interactive cards carry `"schema": "2.0"`, `"config": {"update_multi": true}`,
//! a colored `"header"`, and `"body": {"direction": "vertical", "elements": [...]}`
//! with `markdown` content components and `button` link components using
//! `behaviors: [{"type": "open_url", "default_url": ...}]`.

use crate::channels::url_guard::check_outbound_url;
use crate::error::NotificationError;
use crate::types::{NotificationMessage, Severity};

/// Sends notifications to Lark/Feishu via a custom bot webhook.
#[derive(Debug)]
pub struct LarkSender {
    client: reqwest::Client,
    webhook_url: String,
}

impl LarkSender {
    /// Create a new Lark sender.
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
            return Err(NotificationError::config("lark", "webhook URL is required"));
        }
        check_outbound_url("lark", &webhook_url)?;
        Ok(Self { client, webhook_url })
    }

    /// Build the Lark/Feishu Card JSON 2.0 custom-bot webhook payload for `message`.
    #[must_use]
    pub fn build_payload(message: &NotificationMessage) -> serde_json::Value {
        let url = message.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
        let mut elements: Vec<serde_json::Value> = Vec::new();

        if !message.body.is_empty() || (message.fields.is_empty() && url.is_none()) {
            elements.push(serde_json::json!({
                "tag": "markdown",
                "content": message.body,
            }));
        }

        if !message.fields.is_empty() {
            let lines: Vec<String> =
                message.fields.iter().map(|(k, v)| format!("**{k}:** {v}")).collect();
            elements.push(serde_json::json!({
                "tag": "markdown",
                "content": lines.join("\n"),
            }));
        }

        if let Some(link) = url {
            elements.push(serde_json::json!({
                "tag": "button",
                "text": { "tag": "plain_text", "content": "View Details" },
                "type": "primary",
                "behaviors": [{
                    "type": "open_url",
                    "default_url": link,
                }],
            }));
        }

        let template = match message.severity {
            Severity::Info => "blue",
            Severity::Warn => "orange",
            Severity::Error => "red",
        };

        serde_json::json!({
            "msg_type": "interactive",
            "card": {
                "schema": "2.0",
                "config": {
                    "update_multi": true,
                },
                "header": {
                    "title": {
                        "tag": "plain_text",
                        "content": format!("{} {}", message.severity.emoji(), message.title),
                    },
                    "template": template,
                },
                "body": {
                    "direction": "vertical",
                    "elements": elements,
                },
            },
        })
    }
}

/// Inspect a 2xx Lark webhook response body for logical rejection codes
/// (`code != 0` or legacy `StatusCode != 0`).
fn check_lark_response_body(body: &str) -> Result<(), NotificationError> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return Ok(());
    };
    let Some(obj) = json.as_object() else {
        return Ok(());
    };
    if let Some(code) = obj.get("code").and_then(serde_json::Value::as_i64)
        && code != 0
    {
        let msg = obj.get("msg").and_then(serde_json::Value::as_str).unwrap_or("unknown error");
        return Err(NotificationError::send("lark", format!("webhook error code {code}: {msg}")));
    }
    if let Some(code) = obj.get("StatusCode").and_then(serde_json::Value::as_i64)
        && code != 0
    {
        let msg = obj
            .get("StatusMessage")
            .or_else(|| obj.get("StatusMsg"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown error");
        return Err(NotificationError::send("lark", format!("webhook status code {code}: {msg}")));
    }
    Ok(())
}

#[async_trait::async_trait]
impl super::NotificationSender for LarkSender {
    fn name(&self) -> &'static str {
        "lark"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let payload = Self::build_payload(message);

        let resp = self
            .client
            .post(&self.webhook_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| NotificationError::send("lark", e.to_string()))?;

        let status = resp.status().as_u16();
        let body = crate::channels::read_reply(resp).await;
        if !(200..300).contains(&status) {
            return Err(NotificationError::http("lark", status, body));
        }
        check_lark_response_body(&body)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::channels::NotificationSender as _;

    #[test]
    fn empty_webhook_url_rejected() {
        assert!(LarkSender::new(reqwest::Client::new(), "").is_err());
    }

    #[tokio::test]
    async fn send_reports_http_errors() {
        let sender = LarkSender::new(reqwest::Client::new(), "http://127.0.0.1:1/hook").unwrap();
        let msg = NotificationMessage::new("T", "B").field("k", "v");
        assert!(sender.send(&msg).await.is_err());
    }

    #[test]
    fn payload_snapshot_matches_card_json_2_format() {
        // Documented Card JSON 2.0: schema 2.0, update_multi config, a
        // colored header, and body.elements markdown plus an open_url
        // button (NTF-024).
        let msg = NotificationMessage::new("Deploy Finished", "app web deployed")
            .severity(Severity::Warn)
            .url("https://example.com/d/1")
            .field("app", "web")
            .field("status", "done");
        assert_eq!(
            LarkSender::build_payload(&msg),
            serde_json::json!({
                "msg_type": "interactive",
                "card": {
                    "schema": "2.0",
                    "config": { "update_multi": true },
                    "header": {
                        "title": { "tag": "plain_text", "content": "⚠️ Deploy Finished" },
                        "template": "orange",
                    },
                    "body": {
                        "direction": "vertical",
                        "elements": [
                            { "tag": "markdown", "content": "app web deployed" },
                            { "tag": "markdown", "content": "**app:** web\n**status:** done" },
                            {
                                "tag": "button",
                                "text": { "tag": "plain_text", "content": "View Details" },
                                "type": "primary",
                                "behaviors": [{ "type": "open_url", "default_url": "https://example.com/d/1" }],
                            },
                        ],
                    },
                },
            })
        );
    }

    #[test]
    fn logical_error_codes_are_reported() {
        let err = check_lark_response_body(r#"{"code":19024,"msg":"invalid token"}"#).unwrap_err();
        assert!(err.to_string().contains("19024"), "{err}");
        let err =
            check_lark_response_body(r#"{"StatusCode":3,"StatusMessage":"bad hook"}"#).unwrap_err();
        assert!(err.to_string().contains("bad hook"), "{err}");
        assert!(check_lark_response_body(r#"{"code":0,"msg":"success"}"#).is_ok());
        assert!(check_lark_response_body("not json").is_ok());
    }
}
