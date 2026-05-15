//! Integration tests for GitLab webhook token verification and payload parsing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::gitlab::GitLabClient;
use oxploy_providers::webhook::{GitProvider, WebhookEventKind};

fn make_headers(event_type: &str, token: Option<&str>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gitlab-event", event_type.parse().expect("valid header value"));
    if let Some(t) = token {
        headers.insert("x-gitlab-token", t.parse().expect("valid header value"));
    }
    headers
}

// ===========================================================================
// Token verification
// ===========================================================================

#[test]
fn test_valid_token_accepted() {
    let secret = "my-secret-token";
    let body = br#"{"ref":"refs/heads/main","after":"abc123","project":{"path_with_namespace":"group/project"}}"#;
    let headers = make_headers("Push Hook", Some(secret));

    let result = GitLabClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_ok());
    let event = result.unwrap();
    assert_eq!(event.repository, "group/project");
}

#[test]
fn test_invalid_token_rejected() {
    let secret = "correct-secret";
    let headers = make_headers("Push Hook", Some("wrong-secret"));
    let body = br#"{}"#;

    let result = GitLabClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::InvalidSignature { provider, reason } => {
            assert_eq!(provider, "gitlab");
            assert_eq!(reason, "token mismatch");
        }
        other => panic!("expected InvalidSignature, got: {other:?}"),
    }
}

#[test]
fn test_missing_token_header_rejected() {
    let secret = "my-secret";
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gitlab-event", "Push Hook".parse().expect("valid"));
    let body = br#"{}"#;

    let result = GitLabClient::parse_webhook_payload(&headers, body, Some(secret));
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::InvalidSignature { provider, reason } => {
            assert_eq!(provider, "gitlab");
            assert!(reason.contains("missing"));
        }
        other => panic!("expected InvalidSignature, got: {other:?}"),
    }
}

#[test]
fn test_no_secret_verification_skipped() {
    let body = br#"{"ref":"refs/heads/main","after":"abc123","project":{"path_with_namespace":"group/project"}}"#;
    let headers = make_headers("Push Hook", None);

    let result = GitLabClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_ok());
}

// ===========================================================================
// Push event parsing
// ===========================================================================

#[test]
fn test_push_hook_parsed_correctly() {
    let body = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "abcdef1234567890",
        "before": "0000000000000000",
        "project": {
            "path_with_namespace": "mygroup/myproject"
        },
        "user_username": "testuser"
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Push Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None).expect("parse push hook");
    assert_eq!(event.provider, GitProvider::Gitlab);
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(event.commit_sha.as_deref(), Some("abcdef1234567890"));
    assert_eq!(event.repository, "mygroup/myproject");
}

#[test]
fn test_push_hook_with_deleted_branch() {
    let body = serde_json::json!({
        "ref": "refs/heads/feature-branch",
        "after": "0000000000000000000000000000000000000000",
        "project": { "path_with_namespace": "g/p" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Push Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None).expect("parse push");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/feature-branch"));
}

// ===========================================================================
// Tag push event parsing
// ===========================================================================

#[test]
fn test_tag_push_hook_parsed_as_tag() {
    let body = serde_json::json!({
        "ref": "refs/tags/v1.0.0",
        "after": "cafe12345678",
        "project": { "path_with_namespace": "g/p" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Tag Push Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None).expect("parse tag push");
    assert_eq!(event.kind, WebhookEventKind::Tag);
    assert_eq!(event.r#ref.as_deref(), Some("refs/tags/v1.0.0"));
    assert_eq!(event.commit_sha.as_deref(), Some("cafe12345678"));
}

// ===========================================================================
// Merge request event parsing
// ===========================================================================

#[test]
fn test_merge_request_hook_parsed_correctly() {
    let body = serde_json::json!({
        "object_attributes": {
            "action": "open",
            "source_branch": "feature-branch",
            "target_branch": "main",
            "state": "opened",
            "last_commit": {
                "id": "deadbeef1234567890"
            }
        },
        "project": {
            "path_with_namespace": "g/p"
        }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Merge Request Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None).expect("parse MR hook");
    assert_eq!(event.provider, GitProvider::Gitlab);
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("feature-branch"));
    assert_eq!(event.commit_sha.as_deref(), Some("deadbeef1234567890"));
}

#[test]
fn test_merge_request_hook_with_merge_request_key() {
    let body = serde_json::json!({
        "merge_request": {
            "source_branch": "fix-bug",
            "state": "merged",
            "last_commit": {
                "id": "abc123"
            }
        },
        "project": { "path_with_namespace": "g/p" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Merge Request Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None)
        .expect("parse MR with merge_request key");
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("fix-bug"));
}

// ===========================================================================
// Unknown event type fallback
// ===========================================================================

#[test]
fn test_unknown_event_type_falls_back_to_push() {
    let body = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "unknown123",
        "project": { "path_with_namespace": "g/p" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("Note Hook", None);

    let event = GitLabClient::parse_webhook_payload(&headers, body, None).expect("parse unknown");
    assert_eq!(event.kind, WebhookEventKind::Push);
}

// ===========================================================================
// Malformed payloads
// ===========================================================================

#[test]
fn test_invalid_utf8_body_rejected() {
    let body: &[u8] = &[0xFF, 0xFE, 0xFD];
    let headers = make_headers("Push Hook", None);

    let result = GitLabClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "gitlab"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

#[test]
fn test_invalid_json_body_rejected() {
    let body = b"not json at all";
    let headers = make_headers("Push Hook", None);

    let result = GitLabClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "gitlab"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

// ===========================================================================
// Provider detection
// ===========================================================================

#[test]
fn test_gitlab_detected_from_event_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gitlab-event", "Push Hook".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Gitlab);
}

#[test]
fn test_gitlab_detected_from_token_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-gitlab-token", "secret".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Gitlab);
}
