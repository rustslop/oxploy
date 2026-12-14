//! Integration tests for notification channels using wiremock.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oxploy_notifications::types::{
    NotificationChannel, NotificationEvent, NotificationMessage, Severity,
};
use oxploy_notifications::{
    DiscordSender, GotifySender, NotificationDispatcher, NotificationError, NotificationSender,
    NtfySender, SlackSender, TelegramSender, WebhookSender,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sample_message() -> NotificationMessage {
    NotificationMessage::new("Test Title", "Test body text")
        .severity(Severity::Info)
        .url("https://example.com/details")
        .field("App", "my-app")
        .field("Status", "deployed")
}

fn error_message() -> NotificationMessage {
    NotificationMessage::new("Build Failed", "The build failed with exit code 1")
        .severity(Severity::Error)
}

// ===========================================================================
// Slack
// ===========================================================================

#[tokio::test]
async fn test_slack_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/webhook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let sender = SlackSender::new(
        reqwest::Client::new(),
        format!("{}/webhook", server.uri()),
        None::<String>,
    )
    .expect("slack sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[tokio::test]
async fn test_slack_send_with_channel_override() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(header("Content-Type", "application/json"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let sender = SlackSender::new(
        reqwest::Client::new(),
        format!("{}/webhook", server.uri()),
        Some("#deployments"),
    )
    .expect("slack sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[tokio::test]
async fn test_slack_send_server_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .mount(&server)
        .await;

    let sender = SlackSender::new(
        reqwest::Client::new(),
        format!("{}/webhook", server.uri()),
        None::<String>,
    )
    .expect("slack sender creation should succeed");

    let result = sender.send(&sample_message()).await;
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, NotificationError::Http { status: 500, .. }));
}

#[test]
fn test_slack_rejects_empty_url() {
    let result = SlackSender::new(reqwest::Client::new(), "", None::<String>);
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), NotificationError::Config { .. }));
}

// ===========================================================================
// Telegram
// ===========================================================================

#[tokio::test]
async fn test_telegram_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot123456:ABC/sendMessage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {}
        })))
        .mount(&server)
        .await;

    let sender = TelegramSender::with_base_url(
        reqwest::Client::new(),
        server.uri(),
        "123456:ABC",
        "-1001234567890",
        None::<String>,
    )
    .expect("telegram sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[tokio::test]
async fn test_telegram_send_error_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {}
        })))
        .mount(&server)
        .await;

    let sender = TelegramSender::with_base_url(
        reqwest::Client::new(),
        server.uri(),
        "123456:ABC",
        "-1001234567890",
        None::<String>,
    )
    .expect("telegram sender creation should succeed");

    sender.send(&error_message()).await.expect("send should succeed");
}

#[test]
fn test_telegram_rejects_empty_token() {
    let result = TelegramSender::new(reqwest::Client::new(), "", "chat_id", None::<String>);
    assert!(result.is_err());
}

// ===========================================================================
// Discord
// ===========================================================================

#[tokio::test]
async fn test_discord_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/webhook"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let sender = DiscordSender::new(reqwest::Client::new(), format!("{}/webhook", server.uri()))
        .expect("discord sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[tokio::test]
async fn test_discord_send_error_severity() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(204)).mount(&server).await;

    let sender = DiscordSender::new(reqwest::Client::new(), format!("{}/webhook", server.uri()))
        .expect("discord sender creation should succeed");

    sender.send(&error_message()).await.expect("send should succeed");
}

#[test]
fn test_discord_rejects_empty_url() {
    let result = DiscordSender::new(reqwest::Client::new(), "");
    assert!(result.is_err());
}

// ===========================================================================
// ntfy
// ===========================================================================

#[tokio::test]
async fn test_ntfy_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/my-topic"))
        .and(header("X-Priority", "3"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let sender =
        NtfySender::new(reqwest::Client::new(), server.uri(), "my-topic", None::<String>, 3)
            .expect("ntfy sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[tokio::test]
async fn test_ntfy_send_with_auth() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(header("Authorization", "Bearer my-token"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let sender =
        NtfySender::new(reqwest::Client::new(), server.uri(), "test-topic", Some("my-token"), 5)
            .expect("ntfy sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[test]
fn test_ntfy_rejects_empty_url() {
    let result = NtfySender::new(reqwest::Client::new(), "", "topic", None::<String>, 3);
    assert!(result.is_err());
}

#[test]
fn test_ntfy_rejects_empty_topic() {
    let result = NtfySender::new(reqwest::Client::new(), "https://ntfy.sh", "", None::<String>, 3);
    assert!(result.is_err());
}

// ===========================================================================
// Gotify
// ===========================================================================

#[tokio::test]
async fn test_gotify_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/message"))
        .and(header("X-Gotify-Key", "test-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 1
        })))
        .mount(&server)
        .await;

    let sender = GotifySender::new(reqwest::Client::new(), server.uri(), "test-token", 5)
        .expect("gotify sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[test]
fn test_gotify_rejects_empty_url() {
    let result = GotifySender::new(reqwest::Client::new(), "", "token", 5);
    assert!(result.is_err());
}

#[test]
fn test_gotify_rejects_empty_token() {
    let result = GotifySender::new(reqwest::Client::new(), "https://gotify.example.com", "", 5);
    assert!(result.is_err());
}

// ===========================================================================
// Webhook
// ===========================================================================

#[tokio::test]
async fn test_webhook_send_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify"))
        .and(header("X-Custom-Header", "custom-value"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let mut headers = std::collections::BTreeMap::new();
    headers.insert("X-Custom-Header".to_owned(), "custom-value".to_owned());

    let sender =
        WebhookSender::new(reqwest::Client::new(), format!("{}/notify", server.uri()), headers)
            .expect("webhook sender creation should succeed");

    sender.send(&sample_message()).await.expect("send should succeed");
}

#[test]
fn test_webhook_rejects_empty_url() {
    let result = WebhookSender::new(reqwest::Client::new(), "", std::collections::BTreeMap::new());
    assert!(result.is_err());
}

// ===========================================================================
// Dispatcher
// ===========================================================================

#[tokio::test]
async fn test_dispatcher_registers_and_lists_channels() {
    let mut dispatcher = NotificationDispatcher::new();

    dispatcher
        .register_slack("deploy", "https://hooks.slack.com/test", None::<String>)
        .expect("register should succeed");

    assert!(dispatcher.has_channel(NotificationChannel::Slack));
    assert!(!dispatcher.has_channel(NotificationChannel::Telegram));

    let channels = dispatcher.registered_channels();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].0, NotificationChannel::Slack);
    assert_eq!(channels[0].1, "deploy");
}

#[tokio::test]
async fn test_dispatcher_unregister() {
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_slack("test", "https://hooks.slack.com/test", None::<String>)
        .expect("register should succeed");

    assert!(dispatcher.has_channel(NotificationChannel::Slack));
    assert!(dispatcher.unregister(NotificationChannel::Slack, "test"));
    assert!(!dispatcher.has_channel(NotificationChannel::Slack));
    assert!(!dispatcher.unregister(NotificationChannel::Slack, "test"));
}

#[tokio::test]
async fn test_dispatcher_send_to_unknown_fails() {
    let dispatcher = NotificationDispatcher::new();
    let result =
        dispatcher.send_to(NotificationChannel::Slack, "nonexistent", &sample_message()).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_dispatcher_broadcast_empty() {
    let dispatcher = NotificationDispatcher::new();
    let results = dispatcher.broadcast(&sample_message()).await;
    assert!(results.is_empty());
}

#[tokio::test]
async fn test_dispatcher_send_to_channel_type_empty() {
    let dispatcher = NotificationDispatcher::new();
    let results = dispatcher.send(NotificationChannel::Discord, &sample_message()).await;
    assert!(results.is_empty());
}

// ===========================================================================
// Types
// ===========================================================================

#[test]
fn test_notification_channel_as_str() {
    assert_eq!(NotificationChannel::Slack.as_str(), "slack");
    assert_eq!(NotificationChannel::Telegram.as_str(), "telegram");
    assert_eq!(NotificationChannel::Discord.as_str(), "discord");
    assert_eq!(NotificationChannel::Email.as_str(), "email");
    assert_eq!(NotificationChannel::Gotify.as_str(), "gotify");
    assert_eq!(NotificationChannel::Ntfy.as_str(), "ntfy");
    assert_eq!(NotificationChannel::Webhook.as_str(), "webhook");
}

#[test]
fn test_severity_emoji() {
    assert_eq!(Severity::Info.emoji(), "ℹ️");
    assert_eq!(Severity::Warn.emoji(), "⚠️");
    assert_eq!(Severity::Error.emoji(), "❌");
}

#[test]
fn test_severity_discord_color() {
    assert_eq!(Severity::Info.discord_color(), 0x3498db);
    assert_eq!(Severity::Warn.discord_color(), 0xf39c12);
    assert_eq!(Severity::Error.discord_color(), 0xe74c3c);
}

#[test]
fn test_notification_message_builder() {
    let msg = NotificationMessage::new("Title", "Body")
        .severity(Severity::Error)
        .url("https://example.com")
        .field("key1", "value1")
        .field("key2", "value2");

    assert_eq!(msg.title, "Title");
    assert_eq!(msg.body, "Body");
    assert_eq!(msg.severity, Severity::Error);
    assert_eq!(msg.url.as_deref(), Some("https://example.com"));
    assert_eq!(msg.fields.len(), 2);
    assert_eq!(msg.fields.get("key1").unwrap(), "value1");
}

#[test]
fn test_notification_message_default_severity() {
    let msg = NotificationMessage::new("T", "B");
    assert_eq!(msg.severity, Severity::Info);
    assert!(msg.url.is_none());
    assert!(msg.fields.is_empty());
}

#[test]
fn test_notification_error_constructors() {
    let err = NotificationError::http("slack", 500, "server error");
    assert!(matches!(err, NotificationError::Http { status: 500, .. }));

    let err = NotificationError::config("ntfy", "missing url");
    assert!(matches!(err, NotificationError::Config { .. }));

    let err = NotificationError::send("telegram", "timeout");
    assert!(matches!(err, NotificationError::Send { .. }));

    let err = NotificationError::template("email", "parse failed");
    assert!(matches!(err, NotificationError::Template { .. }));
}

#[test]
fn test_notification_channel_display() {
    assert_eq!(format!("{}", NotificationChannel::Slack), "slack");
    assert_eq!(format!("{}", NotificationChannel::Discord), "discord");
}

#[test]
fn test_severity_default() {
    assert_eq!(Severity::default(), Severity::Info);
}

// ===========================================================================
// Telegram per-event threads (NTF-026, P13.S03)
// ===========================================================================

#[tokio::test]
async fn channels_telegram_message_reaches_configured_thread_in_fake_server() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot123456:ABC/sendMessage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {}
        })))
        .mount(&server)
        .await;

    let sender = TelegramSender::with_base_url(
        reqwest::Client::new(),
        server.uri(),
        "123456:ABC",
        "-1001234567890",
        Some("7"),
    )
    .expect("telegram sender creation should succeed")
    .with_event_thread_ids(std::collections::BTreeMap::from([
        (NotificationEvent::AppDeploy, "42".to_owned()),
        (NotificationEvent::BackupFailed, "77".to_owned()),
    ]));

    let deploy = NotificationMessage::new("Deploy", "app deployed").field("event", "app_deploy");
    let backup =
        NotificationMessage::new("Backup Failed", "no backup").field("event", "backup_failed");
    let other = NotificationMessage::new("Threshold", "cpu hot").field("event", "server_threshold");
    let plain = NotificationMessage::new("Plain", "no event field");
    for message in [&deploy, &backup, &other, &plain] {
        sender.send(message).await.expect("send should succeed");
    }

    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), 4);
    let thread_of = |index: usize| {
        let body: serde_json::Value =
            serde_json::from_slice(&requests[index].body).expect("telegram payload is JSON");
        body["message_thread_id"].as_str().map(str::to_owned)
    };
    assert_eq!(thread_of(0).as_deref(), Some("42"), "app_deploy goes to its topic");
    assert_eq!(thread_of(1).as_deref(), Some("77"), "backup_failed goes to its topic");
    assert_eq!(thread_of(2).as_deref(), Some("7"), "an unlisted event falls back to the default");
    assert_eq!(thread_of(3).as_deref(), Some("7"), "no event falls back to the default");
}

#[test]
fn channels_telegram_parse_event_thread_ids_skips_unknown_and_blank() {
    let stored = serde_json::json!({
        "app_deploy": "42",
        "backup_failed": 99,
        "no_such_event": "5",
        "server_threshold": "   ",
        "docker_cleanup": " 12 ",
    });
    let parsed = TelegramSender::parse_event_thread_ids(Some(&stored));
    assert_eq!(parsed.get(&NotificationEvent::AppDeploy).map(String::as_str), Some("42"));
    assert_eq!(parsed.get(&NotificationEvent::BackupFailed).map(String::as_str), Some("99"));
    assert_eq!(parsed.get(&NotificationEvent::DockerCleanup).map(String::as_str), Some("12"));
    assert!(!parsed.contains_key(&NotificationEvent::ServerThreshold));
    assert_eq!(parsed.len(), 3);
    assert_eq!(TelegramSender::parse_event_thread_ids(None), std::collections::BTreeMap::new());
}

// ===========================================================================
// Pushover and Resend against fake servers (P13.S03)
// ===========================================================================

#[tokio::test]
async fn channels_pushover_posts_to_fake_server() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": 1})))
        .mount(&server)
        .await;

    let sender = oxploy_notifications::PushoverSender::with_base_url(
        reqwest::Client::new(),
        format!("{}/messages", server.uri()),
        "userkey".to_owned(),
        "apitoken".to_owned(),
        0,
        None,
        None,
    );
    sender.send(&sample_message()).await.expect("send should succeed");

    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("pushover payload is JSON");
    assert_eq!(body["user"], "userkey");
    assert_eq!(body["title"], "Test Title");
    assert_eq!(body["message"], "Test body text");
    assert_eq!(body["priority"], 0);
}

#[tokio::test]
async fn channels_resend_posts_to_fake_server() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emails"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "mail-1"})))
        .mount(&server)
        .await;

    let sender = oxploy_notifications::ResendSender::with_base_url(
        reqwest::Client::new(),
        format!("{}/emails", server.uri()),
        "re_test_key".to_owned(),
        "from@example.com".to_owned(),
        vec!["to@example.com".to_owned()],
    );
    sender.send(&sample_message()).await.expect("send should succeed");

    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("resend payload is JSON");
    assert_eq!(body["from"], "from@example.com");
    assert_eq!(body["to"], serde_json::json!(["to@example.com"]));
    assert_eq!(body["subject"], "Test Title");
    assert!(
        body["html"].as_str().expect("html body").contains("Test body text"),
        "resend html carries the message body: {body}"
    );
}
