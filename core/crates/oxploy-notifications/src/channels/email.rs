//! Email notification sender via SMTP (lettre).

#![allow(clippy::unnecessary_literal_bound, clippy::format_push_string)]

use crate::channels::NotificationSender;
use crate::error::NotificationError;
use crate::types::NotificationMessage;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::time::Duration;

const SEND_TIMEOUT: Duration = Duration::from_secs(60);

/// Email sender configuration.
#[derive(Debug, Clone)]
pub struct EmailConfig {
    /// SMTP server hostname.
    pub smtp_server: String,
    /// SMTP server port.
    pub smtp_port: u16,
    /// SMTP username.
    pub username: String,
    /// SMTP password.
    pub password: String,
    /// From address.
    pub from_address: String,
    /// Recipient addresses.
    pub to_addresses: Vec<String>,
}

/// Escape the characters that carry special meaning in HTML markup.
fn html_escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Parse an email address string (e.g., "user@example.com") into a lettre Address.
fn parse_address(addr: &str) -> Result<lettre::Address, String> {
    let (user, domain) =
        addr.trim().rsplit_once('@').ok_or_else(|| format!("missing '@' in address: {addr}"))?;
    lettre::Address::new(user, domain).map_err(|e| e.to_string())
}

/// SMTP email sender.
pub struct EmailSender {
    mailer: AsyncSmtpTransport<Tokio1Executor>,
    from_address: String,
    to_addresses: Vec<String>,
    timeout: Duration,
}

impl std::fmt::Debug for EmailSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailSender")
            .field("from_address", &self.from_address)
            .field("to_addresses", &self.to_addresses)
            .finish_non_exhaustive()
    }
}

impl EmailSender {
    /// Create a new email sender from configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid (empty fields, bad address).
    pub fn new(config: EmailConfig) -> Result<Self, NotificationError> {
        if config.smtp_server.is_empty() {
            return Err(NotificationError::config("email", "SMTP server is required"));
        }
        if config.from_address.is_empty() {
            return Err(NotificationError::config("email", "from address is required"));
        }
        if config.to_addresses.is_empty() {
            return Err(NotificationError::config("email", "at least one recipient is required"));
        }

        let credentials = Credentials::new(config.username.clone(), config.password);

        // STARTTLS is the default. A relay on a private network that offers no
        // STARTTLS (a sidecar Postfix, a mail catcher in development) can be
        // reached in the clear where the deployment opts in with
        // `OXPLOY_SMTP_ALLOW_PLAIN=1`: the mail then crosses that network
        // unencrypted, so the opt-in is the deployment's to make.
        let transport =
            if smtp_plain_allowed(std::env::var("OXPLOY_SMTP_ALLOW_PLAIN").ok().as_deref()) {
                AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.smtp_server)
            } else {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.smtp_server).map_err(
                    |e| NotificationError::config("email", format!("failed to create mailer: {e}")),
                )?
            };
        let mailer = transport.port(config.smtp_port).credentials(credentials).build();

        Ok(Self {
            mailer,
            from_address: config.from_address,
            to_addresses: config.to_addresses,
            timeout: SEND_TIMEOUT,
        })
    }

    /// Build the HTML body of the email for message: its title and body,
    /// a table of its fields, and a details link where it carries one.
    ///
    /// Title, body, field keys and values, and the link URL are HTML-escaped:
    /// they carry resource names and run output, which must not be able to
    /// inject markup into a recipient's mailbox.
    #[must_use]
    pub fn build_html_body(message: &NotificationMessage) -> String {
        let mut html_body = format!(
            "<h2>{} {}</h2>\n<p>{}</p>",
            message.severity.emoji(),
            html_escape(&message.title),
            html_escape(&message.body),
        );

        if !message.fields.is_empty() {
            html_body.push_str("<table style=\"margin-top: 12px;\">");
            for (key, value) in &message.fields {
                html_body.push_str(&format!(
                    "<tr><td style=\"font-weight: bold; padding: 4px 8px;\">{}:</td><td style=\"padding: 4px 8px;\">{}</td></tr>",
                    html_escape(key),
                    html_escape(value)
                ));
            }
            html_body.push_str("</table>");
        }

        if let Some(url) = &message.url {
            html_body.push_str(&format!(
                "<p style=\"margin-top: 12px;\"><a href=\"{}\">View Details</a></p>",
                html_escape(url)
            ));
        }

        html_body
    }
}

/// Whether `OXPLOY_SMTP_ALLOW_PLAIN` opts in to a plain (unencrypted) relay.
fn smtp_plain_allowed(raw: Option<&str>) -> bool {
    matches!(raw.map(str::trim), Some("1" | "true" | "TRUE" | "yes" | "YES"))
}

#[async_trait::async_trait]
impl NotificationSender for EmailSender {
    fn name(&self) -> &str {
        "email"
    }

    async fn send(&self, message: &NotificationMessage) -> Result<(), NotificationError> {
        let from = parse_address(&self.from_address).map_err(|e| {
            NotificationError::config("email", format!("invalid from address: {e}"))
        })?;

        let mut email = Message::builder()
            .from(lettre::message::Mailbox { name: None, email: from })
            .subject(format!("{} {}", message.severity.emoji(), message.title));

        for to in &self.to_addresses {
            let addr = parse_address(to).map_err(|e| {
                NotificationError::config("email", format!("invalid to address {to}: {e}"))
            })?;
            email = email.to(lettre::message::Mailbox { name: None, email: addr });
        }

        let html_body = Self::build_html_body(message);

        let email = email
            .header(ContentType::TEXT_HTML)
            .body(html_body)
            .map_err(|e| NotificationError::send("email", format!("failed to build email: {e}")))?;

        tokio::time::timeout(self.timeout, self.mailer.send(email))
            .await
            .map_err(|_| {
                NotificationError::send(
                    "email",
                    format!("the server did not finish within {} s", self.timeout.as_secs()),
                )
            })?
            .map_err(|e| NotificationError::send("email", format!("failed to send email: {e}")))?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AsyncSmtpTransport, Duration, EmailSender, NotificationMessage, NotificationSender,
        Tokio1Executor, smtp_plain_allowed,
    };

    #[tokio::test]
    async fn a_server_that_never_answers_does_not_hold_the_send() -> std::io::Result<()> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let sender = EmailSender {
            mailer: AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
                .port(port)
                .build(),
            from_address: "panel@example.com".to_owned(),
            to_addresses: vec!["ops@example.com".to_owned()],
            timeout: Duration::from_millis(200),
        };
        let message = NotificationMessage::new("title".to_owned(), "body".to_owned());
        let sent = tokio::time::timeout(Duration::from_secs(5), sender.send(&message)).await;
        let Ok(Err(error)) = sent else {
            return Err(std::io::Error::other("the send did not give up by itself"));
        };
        assert!(error.to_string().contains("did not finish"), "{error}");
        drop(listener);
        Ok(())
    }

    #[test]
    fn plain_smtp_needs_the_env_opt_in() {
        assert!(!smtp_plain_allowed(None));
        assert!(!smtp_plain_allowed(Some("")));
        assert!(!smtp_plain_allowed(Some("0")));
        assert!(!smtp_plain_allowed(Some("false")));
        assert!(smtp_plain_allowed(Some("1")));
        assert!(smtp_plain_allowed(Some("true")));
        assert!(smtp_plain_allowed(Some(" TRUE ")));
    }
}
