//! Integration tests for GitHub API client with wiremock.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::github::GitHubClient;
use oxploy_providers::webhook::GitProvider;

// ===========================================================================
// Webhook parsing with wiremock-mocked signatures
// ===========================================================================

#[tokio::test]
async fn test_github_webhook_signature_verification_integration() {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let secret = "integration-test-secret";
    let payload = serde_json::json!({
        "ref": "refs/heads/main",
        "after": "integration_sha_123",
        "repository": { "full_name": "test/integration" }
    })
    .to_string();

    let body = payload.as_bytes();

    // Compute the real HMAC-SHA256 signature
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
    mac.update(body);
    let result = mac.finalize();
    let signature = format!("sha256={}", hex::encode(result.into_bytes()));

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-event", "push".parse().expect("valid"));
    headers.insert("x-hub-signature-256", signature.parse().expect("valid"));

    let event =
        GitHubClient::parse_webhook_payload(&headers, body, Some(secret)).expect("webhook parse");
    assert_eq!(event.provider, GitProvider::Github);
    assert_eq!(event.repository, "test/integration");
    assert_eq!(event.r#ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(event.commit_sha.as_deref(), Some("integration_sha_123"));
}

#[tokio::test]
async fn test_github_webhook_wrong_secret_rejected() {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let correct_secret = "correct-secret";
    let attacker_secret = "attacker-secret";
    let payload = br#"{"ref":"refs/heads/main","after":"bad_sha"}"#;

    // Sign with wrong secret
    let mut mac = Hmac::<Sha256>::new_from_slice(attacker_secret.as_bytes()).expect("HMAC key");
    mac.update(payload);
    let result = mac.finalize();
    let signature = format!("sha256={}", hex::encode(result.into_bytes()));

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-github-event", "push".parse().expect("valid"));
    headers.insert("x-hub-signature-256", signature.parse().expect("valid"));

    let result =
        GitHubClient::parse_webhook_payload(&headers, payload, Some(correct_secret));
    assert!(result.is_err(), "wrong secret should be rejected");
}

// ===========================================================================
// Repository info (unit-level with wiremock not possible for octocrab,
// but we can test parsing independently)
// ===========================================================================

#[test]
fn test_repo_info_serialization_round_trip() {
    let info = oxploy_providers::github::RepoInfo {
        full_name: "owner/repo".to_owned(),
        private: true,
        default_branch: "develop".to_owned(),
        description: Some("A test repo".to_owned()),
        clone_url: "https://github.com/owner/repo.git".to_owned(),
        ssh_url: "git@github.com:owner/repo.git".to_owned(),
    };

    let json = serde_json::to_string(&info).expect("serialize");
    let deserialized: oxploy_providers::github::RepoInfo =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.full_name, "owner/repo");
    assert!(deserialized.private);
    assert_eq!(deserialized.default_branch, "develop");
    assert_eq!(deserialized.description.as_deref(), Some("A test repo"));
}

#[test]
fn test_branch_serialization_round_trip() {
    let branch = oxploy_providers::github::Branch {
        name: "main".to_owned(),
        commit_sha: "abcdef123456".to_owned(),
    };

    let json = serde_json::to_string(&branch).expect("serialize");
    let deserialized: oxploy_providers::github::Branch =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.name, "main");
    assert_eq!(deserialized.commit_sha, "abcdef123456");
}

#[test]
fn test_deployment_serialization_round_trip() {
    let deployment = oxploy_providers::github::Deployment {
        id: 42,
        r#ref: "main".to_owned(),
        environment: "production".to_owned(),
        description: Some("Deploy v1".to_owned()),
        sha: "abc123".to_owned(),
        creator: "testuser".to_owned(),
    };

    let json = serde_json::to_string(&deployment).expect("serialize");
    let deserialized: oxploy_providers::github::Deployment =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.id, 42);
    assert_eq!(deserialized.r#ref, "main");
    assert_eq!(deserialized.environment, "production");
}
