//! SSRF pins for notification destinations (P18.S01 / REL-001).
//!
//! A webhook or notification URL is dialed by the panel from its own
//! network position, so every URL-taking sender refuses cloud-metadata
//! and link-local literals and non-http schemes at construction, and
//! the dispatcher's default client follows no redirect that could
//! bounce it to a refused address after construction.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;

use oxploy_notifications::channels::{
    DiscordSender, GotifySender, LarkSender, MattermostSender, NtfySender, SlackSender,
    TeamsSender, WebhookSender,
};
use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
use oxploy_notifications::{NotificationDispatcher, NotificationSender};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const METADATA: &str = "http://169.254.169.254/latest/meta-data/iam/security-credentials";

#[test]
fn security_every_url_sender_refuses_cloud_metadata() {
    let client = || reqwest::Client::new();
    assert!(SlackSender::new(client(), METADATA, None::<String>).is_err());
    assert!(DiscordSender::new(client(), METADATA).is_err());
    assert!(TeamsSender::new(client(), METADATA).is_err());
    assert!(LarkSender::new(client(), METADATA).is_err());
    assert!(MattermostSender::new(client(), METADATA, None::<String>, None::<String>).is_err());
    assert!(WebhookSender::new(client(), METADATA, BTreeMap::new()).is_err());
    assert!(GotifySender::new(client(), METADATA, "token", 5).is_err());
    assert!(NtfySender::new(client(), METADATA, "topic", None::<String>, 3).is_err());
}

#[test]
fn security_every_url_sender_refuses_non_http_schemes() {
    let client = || reqwest::Client::new();
    for url in ["file:///etc/passwd", "gopher://example.com/hook"] {
        assert!(SlackSender::new(client(), url, None::<String>).is_err(), "{url}");
        assert!(WebhookSender::new(client(), url, BTreeMap::new()).is_err(), "{url}");
        assert!(GotifySender::new(client(), url, "token", 5).is_err(), "{url}");
    }
}

#[test]
fn security_url_sender_refusal_never_echoes_the_url() {
    let error = SlackSender::new(reqwest::Client::new(), METADATA, None::<String>)
        .expect_err("metadata URL is refused");
    let text = error.to_string();
    assert!(!text.contains("169.254"), "refusal names no address: {text}");
    assert!(!text.contains("security-credentials"), "refusal names no path: {text}");
}

#[tokio::test]
async fn security_dispatcher_does_not_follow_redirect() {
    let server = MockServer::start().await;
    let target = format!("{}/target", server.uri());
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", target.as_str()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/target"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_webhook("hook", format!("{}/hook", server.uri()), BTreeMap::new())
        .expect("loopback webhook registers");
    let message = NotificationMessage::new("title", "body");
    let outcome = dispatcher.send_to(NotificationChannel::Webhook, "hook", &message).await;
    assert!(outcome.is_err(), "a 302 is the sender's HTTP error, not a follow: {outcome:?}");

    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), 1, "the redirect target was never requested");
}
