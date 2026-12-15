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
//! - no cloud-metadata or other link-local literal address
//!   (169.254.169.254, the ECS task metadata address in the same block,
//!   fe80::/10), no unspecified or multicast literal, and no
//!   `metadata.google.internal`;
//! - redirects are not followed, by the default dispatcher client (see
//!   `NotificationDispatcher::new`), so a public URL cannot bounce the
//!   panel to a refused address after construction.
//!
//! What this does not claim: a *name* that resolves to a private or
//! loopback address is still dialed, because LAN notification servers
//! are named that way on purpose, and pinning DNS resolution would break
//! them. Rebinding a name the operator never configured still needs
//! notification-management permission to aim the panel at it. See
//! docs/status/threat-model.md.

use std::net::IpAddr;

use crate::error::NotificationError;

/// Whether a literal host is one the panel must never dial.
fn refused_literal_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("metadata.google.internal") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast(),
        Ok(IpAddr::V6(v6)) => match v6.to_canonical() {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast(),
            IpAddr::V6(v6) => {
                v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        },
        Err(_) => false,
    }
}

/// Check a notification destination URL for `channel`.
///
/// # Errors
///
/// A config error naming the refusal, never the URL: a webhook URL is
/// itself a credential and must not reach a log through an error.
pub(crate) fn check_outbound_url(channel: &str, raw: &str) -> Result<(), NotificationError> {
    let refuse = |why: &str| {
        Err(NotificationError::config(channel, format!("destination URL refused: {why}")))
    };
    let url = match reqwest::Url::parse(raw.trim()) {
        Ok(url) => url,
        Err(_) => return refuse("it is not a URL"),
    };
    if !matches!(url.scheme(), "http" | "https") {
        return refuse("only http and https can be notification destinations");
    }
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return refuse("it names no host");
    };
    if !url.username().is_empty() || url.password().is_some() {
        return refuse("it must not carry credentials; put the credential in the path or a header");
    }
    if refused_literal_host(host) {
        return refuse("it points at a link-local, metadata or unspecified address");
    }
    Ok(())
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
            "http:///hook",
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
