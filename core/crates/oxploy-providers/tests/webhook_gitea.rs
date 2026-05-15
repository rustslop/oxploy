//! Integration tests for Gitea webhook payload parsing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::gitea::GiteaClient;
use oxploy_providers::webhook::{GitProvider, WebhookEventKind};

fn make_headers(event_type: &str, header_name: &str) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    let name: reqwest::header::HeaderName = header_name.parse().expect("valid header name");
    headers.insert(name, event_type.parse().expect("valid header value"));
    headers
}

// ===========================================================================
// Push event parsing
// ===========================================================================

#[test]
fn test_push_event_parsed_correctly() {
    let body = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "abcdef1234567890",
        "before": "0000000000000000",
        "repository": {
            "full_name": "myorg/myrepo"
        },
        "pusher": { "login": "testuser" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("push", "x-gitea-event");

    let event = GiteaClient::parse_webhook_payload(&headers, body, None).expect("parse push");
    assert_eq!(event.provider, GitProvider::Gitea);
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(event.commit_sha.as_deref(), Some("abcdef1234567890"));
    assert_eq!(event.repository, "myorg/myrepo");
}

#[test]
fn test_push_event_with_gogs_header() {
    let body = serde_json::json!({
        "ref": "refs/heads/develop",
        "after": "abc123",
        "repository": { "full_name": "org/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    // Gogs compatibility header
    let headers = make_headers("push", "x-gogs-event");

    let event = GiteaClient::parse_webhook_payload(&headers, body, None)
        .expect("parse push via gogs header");
    assert_eq!(event.provider, GitProvider::Gitea);
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/develop"));
}

// ===========================================================================
// Create / tag event parsing
// ===========================================================================

#[test]
fn test_create_tag_event_parsed_as_tag() {
    let body = serde_json::json!({
        "ref": "v1.0.0",
        "ref_type": "tag",
        "sha": "cafe12345678",
        "repository": { "full_name": "myorg/myrepo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("create", "x-gitea-event");

    let event = GiteaClient::parse_webhook_payload(&headers, body, None).expect("parse tag create");
    assert_eq!(event.kind, WebhookEventKind::Tag);
    assert_eq!(event.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(event.commit_sha.as_deref(), Some("cafe12345678"));
}

#[test]
fn test_create_branch_event_parsed_as_push() {
    let body = serde_json::json!({
        "ref": "new-branch",
        "ref_type": "branch",
        "sha": "feed12345678",
        "repository": { "full_name": "myorg/myrepo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("create", "x-gitea-event");

    let event =
        GiteaClient::parse_webhook_payload(&headers, body, None).expect("parse branch create");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("new-branch"));
}

// ===========================================================================
// Pull request event parsing
// ===========================================================================

#[test]
fn test_pull_request_event_parsed_correctly() {
    let body = serde_json::json!({
        "action": "opened",
        "pull_request": {
            "number": 42,
            "head": {
                "ref": "feature-branch",
                "sha": "deadbeef1234567890"
            },
            "base": {
                "ref": "main"
            }
        },
        "repository": {
            "full_name": "myorg/myrepo"
        }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("pull_request", "x-gitea-event");

    let event = GiteaClient::parse_webhook_payload(&headers, body, None).expect("parse PR");
    assert_eq!(event.provider, GitProvider::Gitea);
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("feature-branch"));
    assert_eq!(event.commit_sha.as_deref(), Some("deadbeef1234567890"));
    assert_eq!(event.repository, "myorg/myrepo");
}

// ===========================================================================
// Unknown event type fallback
// ===========================================================================

#[test]
fn test_unknown_event_type_falls_back_to_push() {
    let body = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "unknown123",
        "repository": { "full_name": "myorg/myrepo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("release", "x-gitea-event");

    let event = GiteaClient::parse_webhook_payload(&headers, body, None).expect("parse unknown");
    assert_eq!(event.kind, WebhookEventKind::Push);
}

#[test]
fn test_no_event_header_falls_back_to_push() {
    let body = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": { "full_name": "org/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = reqwest::header::HeaderMap::new();

    let event = GiteaClient::parse_webhook_payload(&headers, body, None)
        .expect("parse without event header");
    assert_eq!(event.kind, WebhookEventKind::Push);
}

// ===========================================================================
// Malformed payloads
// ===========================================================================

#[test]
fn test_invalid_utf8_body_rejected() {
    let body: &[u8] = &[0xFF, 0xFE, 0xFD];
    let headers = make_headers("push", "x-gitea-event");

    let result = GiteaClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "gitea"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

#[test]
fn test_invalid_json_body_rejected() {
    let body = b"not json at all";
    let headers = make_headers("push", "x-gitea-event");

    let result = GiteaClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "gitea"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

// ===========================================================================
// Provider detection
// ===========================================================================

#[test]
fn test_gitea_detected_from_x_gitea_event_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gitea-event", "push".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Gitea);
}

#[test]
fn test_gitea_detected_from_x_gogs_event_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gogs-event", "push".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Gitea);
}
