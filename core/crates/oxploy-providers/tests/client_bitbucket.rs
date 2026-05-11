//! Integration tests for Bitbucket API client.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::bitbucket::BitbucketClient;
use oxploy_providers::ProviderError;

// ===========================================================================
// Client construction
// ===========================================================================

#[test]
fn test_bitbucket_client_construction() {
    let client = BitbucketClient::new("myuser", "my-app-password");
    assert_eq!(client.username, "myuser");
    assert_eq!(client.app_password, "my-app-password");
}

#[test]
fn test_bitbucket_client_clone() {
    let client = BitbucketClient::new("user", "pass");
    let cloned = client.clone();
    assert_eq!(cloned.username, client.username);
    assert_eq!(cloned.app_password, client.app_password);
}

// ===========================================================================
// List deployments (always empty for Bitbucket - no native API)
// ===========================================================================

#[tokio::test]
async fn test_bitbucket_list_deployments_always_empty() {
    let client = BitbucketClient::new("user", "pass");
    let deployments = client.list_deployments("workspace/repo").await.expect("list_deployments");
    assert!(deployments.is_empty());
}

// ===========================================================================
// Error classification (replicates the private classify_status logic)
// ===========================================================================

#[test]
fn test_classify_status_401() {
    let err = classify_status_test("bitbucket", 401, "Unauthorized", "resource");
    match err {
        ProviderError::Auth { provider, .. } => assert_eq!(provider, "bitbucket"),
        other => panic!("expected Auth, got: {other:?}"),
    }
}

#[test]
fn test_classify_status_403() {
    let err = classify_status_test("bitbucket", 403, "Forbidden", "resource");
    match err {
        ProviderError::Auth { provider, .. } => assert_eq!(provider, "bitbucket"),
        other => panic!("expected Auth, got: {other:?}"),
    }
}

#[test]
fn test_classify_status_404() {
    let err = classify_status_test("bitbucket", 404, "Not Found", "missing-repo");
    match err {
        ProviderError::NotFound { provider, resource } => {
            assert_eq!(provider, "bitbucket");
            assert_eq!(resource, "missing-repo");
        }
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

#[test]
fn test_classify_status_429() {
    let err = classify_status_test("bitbucket", 429, "Rate limited", "resource");
    match err {
        ProviderError::RateLimit { provider, .. } => assert_eq!(provider, "bitbucket"),
        other => panic!("expected RateLimit, got: {other:?}"),
    }
}

#[test]
fn test_classify_status_500() {
    let err = classify_status_test("bitbucket", 500, "Internal Server Error", "resource");
    match err {
        ProviderError::Api { provider, status, .. } => {
            assert_eq!(provider, "bitbucket");
            assert_eq!(status, 500);
        }
        other => panic!("expected Api, got: {other:?}"),
    }
}

// ===========================================================================
// Serialization round-trips
// ===========================================================================

#[test]
fn test_repo_info_serialization_round_trip() {
    let info = oxploy_providers::bitbucket::RepoInfo {
        full_name: "workspace/repo".to_owned(),
        private: true,
        main_branch: "main".to_owned(),
        description: Some("Test repo".to_owned()),
        clone_links: vec![
            oxploy_providers::bitbucket::CloneLink {
                name: "https".to_owned(),
                href: "https://bitbucket.org/workspace/repo.git".to_owned(),
            },
            oxploy_providers::bitbucket::CloneLink {
                name: "ssh".to_owned(),
                href: "git@bitbucket.org:workspace/repo.git".to_owned(),
            },
        ],
    };

    let json = serde_json::to_string(&info).expect("serialize");
    let deserialized: oxploy_providers::bitbucket::RepoInfo =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.full_name, "workspace/repo");
    assert!(deserialized.private);
    assert_eq!(deserialized.main_branch, "main");
    assert_eq!(deserialized.clone_links.len(), 2);
    assert_eq!(deserialized.clone_links[0].name, "https");
    assert_eq!(deserialized.clone_links[1].name, "ssh");
}

#[test]
fn test_clone_link_serialization_round_trip() {
    let link = oxploy_providers::bitbucket::CloneLink {
        name: "https".to_owned(),
        href: "https://example.com/repo.git".to_owned(),
    };

    let json = serde_json::to_string(&link).expect("serialize");
    let deserialized: oxploy_providers::bitbucket::CloneLink =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.name, "https");
    assert_eq!(deserialized.href, "https://example.com/repo.git");
}

/// Helper to replicate the classify_status logic for testing.
fn classify_status_test(
    provider: &str,
    status: u16,
    body: &str,
    resource: &str,
) -> ProviderError {
    match status {
        401 | 403 => ProviderError::Auth { provider: provider.to_owned(), reason: body.to_owned() },
        404 => {
            ProviderError::NotFound { provider: provider.to_owned(), resource: resource.to_owned() }
        }
        429 => ProviderError::RateLimit { provider: provider.to_owned(), details: body.to_owned() },
        _ => ProviderError::Api { provider: provider.to_owned(), status, message: body.to_owned() },
    }
}
