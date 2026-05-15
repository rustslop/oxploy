//! Integration tests for Gitea API client with wiremock.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::gitea::GiteaClient;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ===========================================================================
// Client construction
// ===========================================================================

#[test]
fn test_gitea_client_construction() {
    let client = GiteaClient::new("https://gitea.example.com", "test-token");
    assert_eq!(client.base_url, "https://gitea.example.com");
    assert_eq!(client.token, "test-token");
}

#[test]
fn test_gitea_client_trailing_slash_trimmed() {
    let client = GiteaClient::new("https://gitea.example.com/", "tok");
    assert_eq!(client.base_url, "https://gitea.example.com");
}

// ===========================================================================
// Get repo (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitea_get_repo_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/repo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "full_name": "owner/repo",
            "private": true,
            "default_branch": "main",
            "description": "A Gitea repo",
            "clone_url": "https://gitea.example.com/owner/repo.git",
            "ssh_url": "git@gitea.example.com:owner/repo.git"
        })))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let repo = client.get_repo("owner", "repo").await.expect("get_repo");

    assert_eq!(repo.full_name, "owner/repo");
    assert!(repo.private);
    assert_eq!(repo.default_branch, "main");
    assert_eq!(repo.description.as_deref(), Some("A Gitea repo"));
    assert_eq!(repo.clone_url, "https://gitea.example.com/owner/repo.git");
    assert_eq!(repo.ssh_url, "git@gitea.example.com:owner/repo.git");
}

#[tokio::test]
async fn test_gitea_get_repo_404() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/missing"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "message": "Not Found"
        })))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let result = client.get_repo("owner", "missing").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::NotFound { provider, .. } => assert_eq!(provider, "gitea"),
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_gitea_get_repo_defaults_for_missing_fields() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/minimal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 1
        })))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let repo = client.get_repo("owner", "minimal").await.expect("get_repo");

    assert_eq!(repo.full_name, "owner/minimal");
    assert!(!repo.private);
    assert_eq!(repo.default_branch, "main");
}

// ===========================================================================
// List branches (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitea_list_branches_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/repo/branches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            { "name": "main", "commit": { "id": "sha-main" } },
            { "name": "develop", "commit": { "id": "sha-dev" } }
        ])))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let branches = client.list_branches("owner", "repo").await.expect("list_branches");

    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].name, "main");
    assert_eq!(branches[0].commit_sha, "sha-main");
}

#[tokio::test]
async fn test_gitea_list_branches_empty() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/empty/branches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let branches = client.list_branches("owner", "empty").await.expect("list_branches");

    assert!(branches.is_empty());
}

// ===========================================================================
// Get branch (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitea_get_branch_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v1/repos/owner/repo/branches/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "main",
            "commit": { "id": "sha-branch-main" }
        })))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let branch = client.get_branch("owner", "repo", "main").await.expect("get_branch");

    assert_eq!(branch.name, "main");
    assert_eq!(branch.commit_sha, "sha-branch-main");
}

// ===========================================================================
// List deployments (always empty for Gitea)
// ===========================================================================

#[tokio::test]
async fn test_gitea_list_deployments_always_empty() {
    let client = GiteaClient::new("https://gitea.example.com", "test-token");
    let deployments = client.list_deployments("owner", "repo").await.expect("list_deployments");

    assert!(deployments.is_empty());
}

// ===========================================================================
// Create webhook (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitea_create_webhook_success() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/v1/repos/owner/repo/hooks"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "id": 42,
            "config": { "url": "https://example.com/hook" }
        })))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let webhook = client
        .create_webhook("owner", "repo", "https://example.com/hook", &["push".to_owned()])
        .await
        .expect("create_webhook");

    assert_eq!(webhook.id, 42);
    assert_eq!(webhook.url, "https://example.com/hook");
    assert_eq!(webhook.events, vec!["push"]);
}

// ===========================================================================
// Delete webhook (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitea_delete_webhook_success() {
    let server = MockServer::start().await;

    Mock::given(method("DELETE"))
        .and(path("/api/v1/repos/owner/repo/hooks/42"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let client = GiteaClient::new(&server.uri(), "test-token");
    let result = client.delete_webhook("owner", "repo", 42).await;

    assert!(result.is_ok());
}

// ===========================================================================
// Serialization round-trips
// ===========================================================================

#[test]
fn test_repo_info_serialization_round_trip() {
    let info = oxploy_providers::gitea::RepoInfo {
        full_name: "owner/repo".to_owned(),
        private: false,
        default_branch: "develop".to_owned(),
        description: Some("Gitea test".to_owned()),
        clone_url: "https://gitea.com/owner/repo.git".to_owned(),
        ssh_url: "git@gitea.com:owner/repo.git".to_owned(),
    };

    let json = serde_json::to_string(&info).expect("serialize");
    let deserialized: oxploy_providers::gitea::RepoInfo =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.full_name, "owner/repo");
    assert!(!deserialized.private);
}
