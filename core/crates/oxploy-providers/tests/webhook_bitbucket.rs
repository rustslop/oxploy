//! Integration tests for Bitbucket webhook payload parsing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::bitbucket::BitbucketClient;
use oxploy_providers::webhook::{GitProvider, WebhookEventKind};

fn make_headers(event_key: &str) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-event-key", event_key.parse().expect("valid header value"));
    headers
}

// ===========================================================================
// Push event parsing
// ===========================================================================

#[test]
fn test_repo_push_event_parsed_correctly() {
    let body = serde_json::json!({
        "push": {
            "changes": [
                {
                    "old": { "name": null, "type": null },
                    "new": {
                        "name": "main",
                        "type": "branch",
                        "target": {
                            "hash": "abcdef1234567890",
                            "type": "commit"
                        }
                    }
                }
            ]
        },
        "repository": {
            "full_name": "myworkspace/myrepo"
        },
        "actor": { "username": "testuser" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("repo:push");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse repo:push");
    assert_eq!(event.provider, GitProvider::Bitbucket);
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("main"));
    assert_eq!(event.commit_sha.as_deref(), Some("abcdef1234567890"));
    assert_eq!(event.repository, "myworkspace/myrepo");
}

#[test]
fn test_repo_push_with_tag() {
    let body = serde_json::json!({
        "push": {
            "changes": [
                {
                    "old": { "name": null },
                    "new": {
                        "name": "v1.0.0",
                        "type": "tag",
                        "target": {
                            "hash": "tag123456"
                        }
                    }
                }
            ]
        },
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("repo:push");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse tag push");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert_eq!(event.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(event.commit_sha.as_deref(), Some("tag123456"));
}

#[test]
fn test_repo_push_with_empty_changes() {
    let body = serde_json::json!({
        "push": {
            "changes": []
        },
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("repo:push");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse empty changes");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert!(event.r#ref.is_none());
    assert!(event.commit_sha.is_none());
}

#[test]
fn test_repo_push_with_no_changes_field() {
    let body = serde_json::json!({
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("repo:push");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse no changes");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert!(event.r#ref.is_none());
    assert!(event.commit_sha.is_none());
}

// ===========================================================================
// Pull request event parsing
// ===========================================================================

#[test]
fn test_pr_created_parsed_correctly() {
    let body = serde_json::json!({
        "pullrequest": {
            "id": 42,
            "title": "Add feature",
            "state": "OPEN",
            "source": {
                "branch": {
                    "name": "feature-branch"
                },
                "commit": {
                    "hash": "deadbeef1234"
                }
            },
            "destination": {
                "branch": {
                    "name": "main"
                }
            }
        },
        "repository": {
            "full_name": "myworkspace/myrepo"
        }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("pullrequest:created");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse PR created");
    assert_eq!(event.provider, GitProvider::Bitbucket);
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("feature-branch"));
    assert_eq!(event.commit_sha.as_deref(), Some("deadbeef1234"));
    assert_eq!(event.repository, "myworkspace/myrepo");
}

#[test]
fn test_pr_updated_parsed_correctly() {
    let body = serde_json::json!({
        "pullrequest": {
            "source": {
                "branch": { "name": "updated-branch" },
                "commit": { "hash": "updated1234" }
            }
        },
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("pullrequest:updated");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse PR updated");
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("updated-branch"));
    assert_eq!(event.commit_sha.as_deref(), Some("updated1234"));
}

#[test]
fn test_pr_fulfilled_parsed_correctly() {
    let body = serde_json::json!({
        "pullrequest": {
            "source": {
                "branch": { "name": "merged-branch" },
                "commit": { "hash": "merged1234" }
            }
        },
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("pullrequest:fulfilled");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse PR fulfilled");
    assert_eq!(event.kind, WebhookEventKind::PullRequest);
    assert_eq!(event.r#ref.as_deref(), Some("merged-branch"));
}

// ===========================================================================
// Unknown event type fallback
// ===========================================================================

#[test]
fn test_unknown_event_type_falls_back_to_push() {
    let body = serde_json::json!({
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = make_headers("repo:fork");

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse unknown");
    assert_eq!(event.kind, WebhookEventKind::Push);
    assert!(event.r#ref.is_none());
    assert!(event.commit_sha.is_none());
}

#[test]
fn test_no_event_header_falls_back_to_push() {
    let body = serde_json::json!({
        "repository": { "full_name": "ws/repo" }
    })
    .to_string();
    let body = body.as_bytes();
    let headers = reqwest::header::HeaderMap::new();

    let event =
        BitbucketClient::parse_webhook_payload(&headers, body, None).expect("parse without header");
    assert_eq!(event.kind, WebhookEventKind::Push);
}

// ===========================================================================
// Malformed payloads
// ===========================================================================

#[test]
fn test_invalid_utf8_body_rejected() {
    let body: &[u8] = &[0xFF, 0xFE, 0xFD];
    let headers = make_headers("repo:push");

    let result = BitbucketClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "bitbucket"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

#[test]
fn test_invalid_json_body_rejected() {
    let body = b"not json at all";
    let headers = make_headers("repo:push");

    let result = BitbucketClient::parse_webhook_payload(&headers, body, None);
    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Parse { provider, .. } => assert_eq!(provider, "bitbucket"),
        other => panic!("expected Parse error, got: {other:?}"),
    }
}

// ===========================================================================
// Provider detection
// ===========================================================================

#[test]
fn test_bitbucket_detected_from_event_key_header() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-event-key", "repo:push".parse().expect("valid"));
    assert_eq!(GitProvider::from_headers(&headers).expect("detect"), GitProvider::Bitbucket);
}
