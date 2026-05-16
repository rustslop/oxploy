//! Integration tests for GitHub webhook signature verification and payload parsing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::github::GitHubClient;
use oxploy_providers::webhook::{GitProvider, WebhookEventKind};
use oxploy_providers::webhook_utils::{
    extract_commit_message, extract_image_name, extract_image_tag, extract_image_tag_from_request,
    should_skip_ci,
};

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

// ===========================================================================
// Skip-CI keyword detection
// ===========================================================================

#[test]
fn test_skip_ci_keywords_all_detected() {
    let keywords = ["[skip ci]", "[ci skip]", "[no ci]", "[skip actions]", "[actions skip]"];
    for kw in keywords {
        let message = format!("feat: add new feature {kw}");
        assert!(should_skip_ci(&message), "keyword {kw} should trigger skip");
    }
}

#[test]
fn test_skip_ci_normal_message_not_skipped() {
    assert!(!should_skip_ci("feat: add new feature"));
}

#[test]
fn test_skip_ci_case_sensitive() {
    assert!(!should_skip_ci("feat: [Skip CI] feature"));
    assert!(!should_skip_ci("feat: [SKIP CI] feature"));
    assert!(!should_skip_ci("feat: [CI SKIP] feature"));
}

#[test]
fn test_skip_ci_empty_message() {
    assert!(!should_skip_ci(""));
}

#[test]
fn test_skip_ci_keyword_at_start() {
    assert!(should_skip_ci("[skip ci] initial commit"));
}

#[test]
fn test_skip_ci_keyword_alone() {
    assert!(should_skip_ci("[no ci]"));
}

#[test]
fn test_skip_ci_keyword_in_middle_of_message() {
    assert!(should_skip_ci("fix: resolved bug [ci skip] closes #123"));
}

#[test]
fn test_skip_ci_keyword_near_match_not_triggered() {
    assert!(!should_skip_ci("feat: [skipci]"));
    assert!(!should_skip_ci("feat: [skip cii]"));
    assert!(!should_skip_ci("feat: skip ci without brackets"));
}

// ===========================================================================
// extract_commit_message — provider-specific extraction
// ===========================================================================

#[test]
fn test_extract_commit_message_github_push() {
    let body = serde_json::json!({ "head_commit": { "message": "fix: typo" } });
    assert_eq!(extract_commit_message(Some("push"), None, None, None, None, &body), "fix: typo");
}

#[test]
fn test_extract_commit_message_github_missing_head_commit() {
    let body = serde_json::json!({});
    assert_eq!(extract_commit_message(Some("push"), None, None, None, None, &body), "NEW COMMIT");
}

#[test]
fn test_extract_commit_message_gitlab() {
    let body = serde_json::json!({ "commits": [{ "message": "init" }] });
    assert_eq!(extract_commit_message(None, Some("Push Hook"), None, None, None, &body), "init");
}

#[test]
fn test_extract_commit_message_gitlab_missing_commits() {
    let body = serde_json::json!({});
    assert_eq!(extract_commit_message(None, Some("push"), None, None, None, &body), "NEW COMMIT");
}

#[test]
fn test_extract_commit_message_bitbucket() {
    let body = serde_json::json!({
        "push": { "changes": [{ "new": { "target": { "message": "update" } } }] }
    });
    assert_eq!(extract_commit_message(None, None, Some("repo:push"), None, None, &body), "update");
}

#[test]
fn test_extract_commit_message_bitbucket_empty_changes() {
    let body = serde_json::json!({ "push": { "changes": [] } });
    assert_eq!(
        extract_commit_message(None, None, Some("repo:push"), None, None, &body),
        "NEW COMMIT"
    );
}

#[test]
fn test_extract_commit_message_gitea() {
    let body = serde_json::json!({ "commits": [{ "message": "feat" }] });
    assert_eq!(extract_commit_message(None, None, None, Some("push"), None, &body), "feat");
}

#[test]
fn test_extract_commit_message_soft_serve() {
    let body = serde_json::json!({ "commits": [{ "message": "start" }] });
    assert_eq!(extract_commit_message(None, None, None, None, Some("push"), &body), "start");
}

#[test]
fn test_extract_commit_message_registry_package_with_url() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "package_url": "ghcr.io/owner/repo:latest"
            }
        }
    });
    assert_eq!(
        extract_commit_message(Some("registry_package"), None, None, None, None, &body),
        "Docker GHCR image pushed: ghcr.io/owner/repo:latest"
    );
}

#[test]
fn test_extract_commit_message_registry_package_without_url() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": { "version": "sha256:abc" }
        }
    });
    assert_eq!(
        extract_commit_message(Some("registry_package"), None, None, None, None, &body),
        "Docker GHCR image pushed"
    );
}

#[test]
fn test_extract_commit_message_registry_package_missing_version() {
    let body = serde_json::json!({ "registry_package": {} });
    assert_eq!(
        extract_commit_message(Some("registry_package"), None, None, None, None, &body),
        "Docker GHCR image pushed"
    );
}

#[test]
fn test_extract_commit_message_no_provider() {
    let body = serde_json::json!({});
    assert_eq!(extract_commit_message(None, None, None, None, None, &body), "NEW COMMIT");
}

#[test]
fn test_extract_commit_message_github_skip_ci_keyword_present() {
    let body = serde_json::json!({
        "head_commit": { "message": "feat: add new feature [skip ci]" }
    });
    let msg = extract_commit_message(Some("push"), None, None, None, None, &body);
    assert!(should_skip_ci(&msg));
}

#[test]
fn test_extract_commit_message_github_no_skip_keyword() {
    let body = serde_json::json!({
        "head_commit": { "message": "feat: add new feature" }
    });
    let msg = extract_commit_message(Some("push"), None, None, None, None, &body);
    assert!(!should_skip_ci(&msg));
}

// ===========================================================================
// extractImageTagFromRequest — registry_package tag extraction
// ===========================================================================

#[test]
fn test_extract_image_tag_from_request_container_metadata() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "container_metadata": {
                    "tag": { "name": "v1.0.0", "digest": "sha256:abc123..." }
                },
                "package_url": "ghcr.io/owner/repo:v1.0.0"
            }
        }
    });
    assert_eq!(
        extract_image_tag_from_request(Some("registry_package"), &body),
        Some("v1.0.0".to_owned())
    );
}

#[test]
fn test_extract_image_tag_from_request_metadata_digest_falls_to_url() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "container_metadata": {
                    "tag": { "name": "sha256:abc123...", "digest": "sha256:abc123..." }
                },
                "package_url": "ghcr.io/owner/repo:latest"
            }
        }
    });
    assert_eq!(
        extract_image_tag_from_request(Some("registry_package"), &body),
        Some("latest".to_owned())
    );
}

#[test]
fn test_extract_image_tag_from_request_no_metadata_uses_url() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "package_url": "ghcr.io/owner/repo:1.2.3"
            }
        }
    });
    assert_eq!(
        extract_image_tag_from_request(Some("registry_package"), &body),
        Some("1.2.3".to_owned())
    );
}

#[test]
fn test_extract_image_tag_from_request_various_tag_formats() {
    let cases = [
        ("ghcr.io/owner/repo:latest", "latest"),
        ("ghcr.io/owner/repo:v1.0.0", "v1.0.0"),
        ("ghcr.io/owner/repo:1.2.3", "1.2.3"),
        ("ghcr.io/owner/repo:dev", "dev"),
    ];
    for (url, expected) in cases {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "package_url": url
                }
            }
        });
        assert_eq!(
            extract_image_tag_from_request(Some("registry_package"), &body),
            Some(expected.to_owned()),
            "failed for {url}"
        );
    }
}

#[test]
fn test_extract_image_tag_from_request_non_registry_event_is_none() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": { "package_url": "ghcr.io/owner/repo:latest" }
        }
    });
    assert_eq!(extract_image_tag_from_request(Some("push"), &body), None);
}

#[test]
fn test_extract_image_tag_from_request_missing_package_version() {
    let body = serde_json::json!({ "registry_package": {} });
    assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
}

#[test]
fn test_extract_image_tag_from_request_url_no_tag() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "package_url": "ghcr.io/owner/repo"
            }
        }
    });
    assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
}

#[test]
fn test_extract_image_tag_from_request_url_ends_with_colon() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "package_url": "ghcr.io/owner/repo:",
                "container_metadata": {
                    "tag": { "name": "", "digest": "sha256:abc123..." }
                }
            }
        }
    });
    assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
}

#[test]
fn test_extract_image_tag_from_request_empty_tag_name() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "container_metadata": {
                    "tag": { "name": "", "digest": "sha256:abc123..." }
                },
                "package_url": "ghcr.io/owner/repo:"
            }
        }
    });
    assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
}

#[test]
fn test_extract_image_tag_from_request_metadata_matches_version_uses_url() {
    let body = serde_json::json!({
        "registry_package": {
            "package_version": {
                "version": "sha256:abc123...",
                "container_metadata": {
                    "tag": { "name": "sha256:abc123...", "digest": "sha256:abc123..." }
                },
                "package_url": "ghcr.io/owner/repo:latest"
            }
        }
    });
    assert_eq!(
        extract_image_tag_from_request(Some("registry_package"), &body),
        Some("latest".to_owned())
    );
}

// ===========================================================================
// extractImageName — Docker image name parsing
// ===========================================================================

#[test]
fn test_extract_image_name_with_tag() {
    assert_eq!(extract_image_name(Some("my-image:latest")), Some("my-image".to_owned()));
    assert_eq!(extract_image_name(Some("my-image:1.0.0")), Some("my-image".to_owned()));
    assert_eq!(
        extract_image_name(Some("ghcr.io/owner/repo:latest")),
        Some("ghcr.io/owner/repo".to_owned())
    );
}

#[test]
fn test_extract_image_name_without_tag() {
    assert_eq!(extract_image_name(Some("my-image")), Some("my-image".to_owned()));
    assert_eq!(
        extract_image_name(Some("ghcr.io/owner/repo")),
        Some("ghcr.io/owner/repo".to_owned())
    );
}

#[test]
fn test_extract_image_name_with_port() {
    assert_eq!(
        extract_image_name(Some("registry:5000/image:tag")),
        Some("registry:5000/image".to_owned())
    );
    assert_eq!(
        extract_image_name(Some("localhost:5000/my-app:latest")),
        Some("localhost:5000/my-app".to_owned())
    );
}

#[test]
fn test_extract_image_name_complex_paths() {
    assert_eq!(
        extract_image_name(Some("myregistryhost:5000/fedora/httpd:version1.0")),
        Some("myregistryhost:5000/fedora/httpd".to_owned())
    );
    assert_eq!(
        extract_image_name(Some("registry.example.com:8080/ns/app:v1.2.3")),
        Some("registry.example.com:8080/ns/app".to_owned())
    );
}

#[test]
fn test_extract_image_name_null_and_empty() {
    assert_eq!(extract_image_name(None), None);
    assert_eq!(extract_image_name(Some("")), None);
}

#[test]
fn test_extract_image_name_multiple_colons() {
    assert_eq!(extract_image_name(Some("image:tag:extra")), Some("image:tag".to_owned()));
    assert_eq!(extract_image_name(Some("registry:5000:invalid")), Some("registry:5000".to_owned()));
}

// ===========================================================================
// extractImageTag — Docker image tag parsing
// ===========================================================================

#[test]
fn test_extract_image_tag_with_tag() {
    assert_eq!(extract_image_tag(Some("my-image:latest")), Some("latest".to_owned()));
    assert_eq!(extract_image_tag(Some("my-image:1.0.0")), Some("1.0.0".to_owned()));
    assert_eq!(extract_image_tag(Some("ghcr.io/owner/repo:v1.2.3")), Some("v1.2.3".to_owned()));
}

#[test]
fn test_extract_image_tag_without_tag_returns_latest() {
    assert_eq!(extract_image_tag(Some("my-image")), Some("latest".to_owned()));
    assert_eq!(extract_image_tag(Some("ghcr.io/owner/repo")), Some("latest".to_owned()));
}

#[test]
fn test_extract_image_tag_complex_paths() {
    assert_eq!(
        extract_image_tag(Some("myregistryhost:5000/fedora/httpd:version1.0")),
        Some("version1.0".to_owned())
    );
    assert_eq!(
        extract_image_tag(Some("registry.example.com:8080/ns/app:v1.2.3")),
        Some("v1.2.3".to_owned())
    );
}

#[test]
fn test_extract_image_tag_null_and_empty() {
    assert_eq!(extract_image_tag(None), None);
    assert_eq!(extract_image_tag(Some("")), None);
}

#[test]
fn test_extract_image_tag_multiple_colons() {
    assert_eq!(extract_image_tag(Some("image:tag:extra")), Some("extra".to_owned()));
    assert_eq!(extract_image_tag(Some("registry:5000/image:tag")), Some("tag".to_owned()));
}

#[test]
fn test_extract_image_tag_numeric() {
    assert_eq!(extract_image_tag(Some("my-image:123")), Some("123".to_owned()));
    assert_eq!(extract_image_tag(Some("my-image:1")), Some("1".to_owned()));
}

#[test]
fn test_extract_image_tag_registry_port_no_tag() {
    assert_eq!(
        extract_image_tag(Some("registry.example.com:5000/myimage")),
        Some("latest".to_owned())
    );
    assert_eq!(extract_image_tag(Some("registry:5000/fedora/httpd")), Some("latest".to_owned()));
    assert_eq!(extract_image_tag(Some("localhost:5000/myapp")), Some("latest".to_owned()));
    assert_eq!(extract_image_tag(Some("my-registry.io:443/org/app")), Some("latest".to_owned()));
}

#[test]
fn test_extract_image_tag_registry_port_with_tag() {
    assert_eq!(extract_image_tag(Some("registry:5000/image:tag")), Some("tag".to_owned()));
    assert_eq!(
        extract_image_tag(Some("registry.example.com:5000/myimage:v2.0")),
        Some("v2.0".to_owned())
    );
    assert_eq!(
        extract_image_tag(Some("localhost:5000/app:sha-abc123")),
        Some("sha-abc123".to_owned())
    );
}
