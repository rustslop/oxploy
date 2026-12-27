//! SSRF guard for operator-configured notification URLs (P18.S01).
//!
//! Every URL a notification sender posts to is written by a user with
//! notification-management permission, and the panel follows it from its
//! own network position. That makes the URL a server-side request
//! forgery surface: the checks here refuse the shapes that must never be
//! dialed from the panel, while keeping the self-hosted cases Oxploy is
//! deployed for (a Gotify, ntfy or Mattermost on the LAN, over plain
//! http, on any port):
//!
//! - http or https only, with a host, and no credentials in the URL;
//! - no cloud-metadata, link-local, unspecified or multicast host, as
//!   [`oxploy_infra::outbound`] judges it, neither as written nor as a name
//!   resolves;
//! - redirects are not followed, by the default dispatcher client (see
//!   `NotificationDispatcher::new`).
//!
//! A name that resolves to a private or loopback address is still dialed,
//! because LAN notification servers are named that way on purpose. See
//! docs/status/threat-model.md.

use oxploy_infra::outbound::{Refusal, check_url};

use crate::error::NotificationError;

/// Check a notification destination URL for `channel`.
///
/// # Errors
///
/// A config error naming the refusal, never the URL: a webhook URL is
/// itself a credential and must not reach a log through an error.
pub fn check_outbound_url(channel: &str, raw: &str) -> Result<(), NotificationError> {
    check_url(raw).map(drop).map_err(|refusal| {
        let why = match refusal {
            Refusal::Credentials => {
                "it must not carry credentials; put the credential in the path or a header"
                    .to_owned()
            }
            other => other.to_string(),
        };
        NotificationError::config(channel, format!("destination URL refused: {why}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_notification_url_allows_public_and_self_hosted() {
        for url in [
            "https://hooks.slack.com/services/T000/B000/secret",
            "https://discord.com/api/webhooks/1/secret",
            "http://127.0.0.1:8080/hook",
            "http://192.168.1.20:8080/message",
            "https://gotify.example.com:8443/message?token=x",
            "http://ntfy.internal/topic",
            "http://[fd00::1]/hook",
        ] {
            assert!(check_outbound_url("webhook", url).is_ok(), "{url} is allowed");
        }
    }

    #[test]
    fn security_notification_url_refuses_cloud_metadata_literals() {
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "http://169.254.170.2/v2/credentials/task",
            "http://[::ffff:169.254.169.254]/",
            "http://[fe80::1]/hook",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://0.0.0.0/hook",
            "http://[::]/hook",
        ] {
            assert!(check_outbound_url("webhook", url).is_err(), "{url} is refused");
        }
    }

    #[test]
    fn security_notification_url_refuses_non_http_and_credentialed() {
        for url in [
            "file:///etc/passwd",
            "gopher://example.com/hook",
            "ftp://example.com/hook",
            "https://user:password@example.com/hook",
            "https://user@example.com/hook",
            "not a url",
            "example.com/hook",
        ] {
            assert!(check_outbound_url("webhook", url).is_err(), "{url} is refused");
        }
    }

    #[test]
    fn security_notification_url_error_never_echoes_the_url() {
        let secret = "http://169.254.169.254/latest/meta-data/iam/security-credentials";
        let rendered = format!("{:?}", check_outbound_url("slack", secret));
        assert!(rendered.contains("refused"), "refused: {rendered}");
        assert!(!rendered.contains("169.254"), "the refusal names no address: {rendered}");
        assert!(!rendered.contains("security-credentials"), "the refusal names no path");
    }
}
