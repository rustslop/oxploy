//! Integration tests for GitHub webhook signature verification and payload parsing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::github::GitHubClient;
use oxploy_providers::webhook::{GitProvider, WebhookEventKind};

use hmac::{Hmac, Mac};
use sha2::Sha256;

fn make_github_signature(secret: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
    mac.update(body);
    let result = mac.finalize();
    format!("sha256={}", hex::encode(result.into_bytes()))
}

fn make_headers(event_type: &str, signature: Option<&str>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-event", event_type.parse().expect("valid header value"));
    headers.insert("x-github-delivery", "1234-abcd".parse().expect("valid header value"));
    if let Some(sig) = signature {
        headers.insert("x-hub-signature-256", sig.parse().expect("valid header value"));
    }
    headers
}

// ===========================================================================
// Signature verification
// ===========================================================================

#[test]
fn test_valid_signature_accepted() {
    let secret = "my-webhook-secret";
    let body = br#"{"ref":"refs/heads/main","after":"abc123"}"#;
    let sig = make_github_signature(secret, body);
    let headers = make_headers("push", Some(&sig));

    let result = GitHubClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_ok());
}

#[test]
fn test_invalid_signature_rejected() {
    let secret = "my-webhook-secret";
    let body = br#"{"ref":"refs/heads/main","after":"abc123"}"#;
    let headers = make_headers(
        "push",
        Some("sha256=0000000000000000000000000000000000000000000000000000000000000000"),
    );

    let result = GitHubClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::InvalidSignature { provider, reason } => {
            assert_eq!(provider, "github");
            assert_eq!(reason, "signature mismatch");
        }
        other => panic!("expected InvalidSignature, got: {other:?}"),
    }
}

#[test]
fn test_missing_signature_header_rejected() {
    let secret = "my-webhook-secret";
    let body = br#"{"ref":"refs/heads/main","after":"abc123"}"#;
    // No x-hub-signature-256 header
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-event", "push".parse().expect("valid header value"));

    let result = GitHubClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::InvalidSignature { provider, reason } => {
            assert_eq!(provider, "github");
            assert!(reason.contains("missing"));
        }
        other => panic!("expected InvalidSignature, got: {other:?}"),
    }
}

#[test]
fn test_signature_without_sha256_prefix_rejected() {
    let secret = "my-webhook-secret";
    let body = br#"{"ref":"refs/heads/main","after":"abc123"}"#;
    let headers = make_headers("push", Some("abcdef123456"));

    let result = GitHubClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::InvalidSignature { provider, reason } => {
            assert_eq!(provider, "github");
            assert!(reason.contains("prefix"));
        }
        other => panic!("expected InvalidSignature, got: {other:?}"),
    }
}

#[test]
fn test_no_secret_verification_skipped() {
    let body =
        br#"{"ref":"refs/heads/main","after":"abc123","repository":{"full_name":"owner/repo"}}"#;
    let headers = make_headers("push", None);

    // No secret provided -> signature verification is skipped
    let result = GitHubClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_ok());
    let event = result.unwrap();
    assert_eq!(event.provider, GitProvider::Github);
    assert_eq!(event.repository, "owner/repo");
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
        "sender": { "login": "testuser" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("push", None);

    let event = GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse push");
    assert_eq!(event.provider, GitProvider::Github);
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(event.commit_sha.as_deref(), Some("abcdef1234567890"));
    assert_eq!(event.repository, "myorg/myrepo");
}

#[test]
fn test_push_event_missing_fields_defaults() {
    let body = serde_json::json!({
        "repository": { "full_name": "myorg/myrepo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("push", None);

    let event = GitHubClient::parse_webhook_payload(&headers, body, None)
        .expect("parse push with missing fields");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert!(event.r#ref.is_none());
    assert!(event.commit_sha.is_none());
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
    let headers = make_headers("pull_request", None);

    let event = GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse PR");
    assert_eq!(event.provider, GitProvider::Github);
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("feature-branch"));
    assert_eq!(event.commit_sha.as_deref(), Some("deadbeef1234567890"));
    assert_eq!(event.repository, "myorg/myrepo");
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
    let headers = make_headers("create", None);

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse tag create");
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
    let headers = make_headers("create", None);

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse branch create");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("new-branch"));
}

// ===========================================================================
// Deployment event parsing
// ===========================================================================

#[test]
fn test_deployment_event_parsed_correctly() {
    let body = serde_json::json!({
        "deployment": {
            "id": 1,
            "ref": "main",
            "sha": "abcd12345678",
            "environment": "production"
        },
        "repository": { "full_name": "myorg/myrepo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("deployment", None);

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse deployment");
    assert_eq!(event.kind, WebhookEventKind::Deployment);
    assert_eq!(event.r#ref.as_deref(), Some("main"));
    assert_eq!(event.commit_sha.as_deref(), Some("abcd12345678"));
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
    let headers = make_headers("issues", None);

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse unknown event");
    assert_eq!(event.kind, WebhookEventKind::Push);
}

// ===========================================================================
// Malformed payloads
// ===========================================================================

#[test]
fn test_invalid_utf8_body_rejected() {
    let body: &[u8] = &[0xFF, 0xFE, 0xFD];
    let headers = make_headers("push", None);

    let result = GitHubClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => {
            assert_eq!(provider, "github");
        }
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

#[test]
fn test_invalid_json_body_rejected() {
    let body = b"not json at all";
    let headers = make_headers("push", None);

    let result = GitHubClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => {
            assert_eq!(provider, "github");
        }
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

#[test]
fn test_empty_body_accepted_with_defaults() {
    let body = b"{}";
    let headers = make_headers("push", None);

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, None).expect("parse empty body");
    assert_eq!(event.provider, GitProvider::Github);
    assert!(event.r#ref.is_none());
    assert!(event.commit_sha.is_none());
    assert_eq!(event.repository, "");
}

// ===========================================================================
// Provider detection
// ===========================================================================

#[test]
fn test_github_detected_from_headers() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-event", "push".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Github);
}

#[test]
fn test_github_detected_from_delivery_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-delivery", "1234".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Github);
}
