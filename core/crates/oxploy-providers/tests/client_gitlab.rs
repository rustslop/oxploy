//! Integration tests for GitLab API client with wiremock.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::gitlab::GitLabClient;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ===========================================================================
// Client construction
// ===========================================================================

#[test]
fn test_gitlab_client_construction() {
    let client = GitLabClient::new("https://gitlab.com", "glpat-test-token");
    assert_eq!(client.base_url, "https://gitlab.com");
    assert_eq!(client.token, "glpat-test-token");
}

#[test]
fn test_gitlab_client_trailing_slash_trimmed() {
    let client = GitLabClient::new("https://gitlab.example.com/", "tok");
    assert_eq!(client.base_url, "https://gitlab.example.com");
}

// ===========================================================================
// Get repo (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_get_repo_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject"))
        .and(header("PRIVATE-TOKEN", "test-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 123,
            "path_with_namespace": "group/project",
            "visibility": "private",
            "default_branch": "main",
            "description": "Test project",
            "http_url_to_repo": "https://gitlab.com/group/project.git",
            "ssh_url_to_repo": "git@gitlab.com:group/project.git"
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let repo = client.get_repo("group/project").await.expect("get_repo should succeed");

    assert_eq!(repo.path_with_namespace, "group/project");
    assert_eq!(repo.visibility, "private");
    assert_eq!(repo.default_branch, "main");
    assert_eq!(repo.description.as_deref(), Some("Test project"));
    assert_eq!(repo.http_url_to_repo, "https://gitlab.com/group/project.git");
    assert_eq!(repo.ssh_url_to_repo, "git@gitlab.com:group/project.git");
}

#[tokio::test]
async fn test_gitlab_get_repo_404() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fmissing"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "message": "404 Project Not Found"
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let result = client.get_repo("group/missing").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::NotFound { provider, resource } => {
            assert_eq!(provider, "gitlab");
            assert_eq!(resource, "group/missing");
        }
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_gitlab_get_repo_401() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "message": "401 Unauthorized"
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "bad-token");
    let result = client.get_repo("group/project").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::Auth { provider, .. } => assert_eq!(provider, "gitlab"),
        other => panic!("expected Auth, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_gitlab_get_repo_defaults_for_missing_fields() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fminimal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 1
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let repo = client.get_repo("group/minimal").await.expect("get_repo");

    assert_eq!(repo.path_with_namespace, "group/minimal");
    assert_eq!(repo.visibility, "private");
    assert_eq!(repo.default_branch, "main");
    assert!(repo.description.is_none());
}

// ===========================================================================
// List branches (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_list_branches_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject/repository/branches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {
                "name": "main",
                "commit": { "id": "sha-main-123" }
            },
            {
                "name": "develop",
                "commit": { "id": "sha-develop-456" }
            }
        ])))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let branches = client.list_branches("group/project").await.expect("list_branches");

    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].name, "main");
    assert_eq!(branches[0].commit_sha, "sha-main-123");
    assert_eq!(branches[1].name, "develop");
    assert_eq!(branches[1].commit_sha, "sha-develop-456");
}

#[tokio::test]
async fn test_gitlab_list_branches_empty() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fempty/repository/branches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let branches = client.list_branches("group/empty").await.expect("list_branches");

    assert!(branches.is_empty());
}

// ===========================================================================
// Get branch (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_get_branch_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject/repository/branches/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "main",
            "commit": { "id": "branch-sha-789" }
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let branch = client.get_branch("group/project", "main").await.expect("get_branch");

    assert_eq!(branch.name, "main");
    assert_eq!(branch.commit_sha, "branch-sha-789");
}

// ===========================================================================
// List deployments (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_list_deployments_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject/deployments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {
                "id": 1,
                "ref": "main",
                "environment": "production",
                "sha": "deploy-sha-1",
                "user": { "username": "deployer" }
            }
        ])))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let deployments = client.list_deployments("group/project").await.expect("list_deployments");

    assert_eq!(deployments.len(), 1);
    assert_eq!(deployments[0].id, 1);
    assert_eq!(deployments[0].r#ref, "main");
    assert_eq!(deployments[0].environment, "production");
    assert_eq!(deployments[0].sha, "deploy-sha-1");
    assert_eq!(deployments[0].deployer, "deployer");
}

#[tokio::test]
async fn test_gitlab_list_deployments_empty() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/v4/projects/group%2Fproject/deployments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let deployments = client.list_deployments("group/project").await.expect("list_deployments");

    assert!(deployments.is_empty());
}

// ===========================================================================
// Create webhook (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_create_webhook_success() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/v4/projects/group%2Fproject/hooks"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "id": 99,
            "url": "https://example.com/webhook"
        })))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let webhook = client
        .create_webhook(
            "group/project",
            "https://example.com/webhook",
            &["push".to_owned(), "pull_request".to_owned()],
        )
        .await
        .expect("create_webhook");

    assert_eq!(webhook.id, 99);
    assert_eq!(webhook.url, "https://example.com/webhook");
    assert_eq!(webhook.events, vec!["push", "pull_request"]);
}

// ===========================================================================
// Delete webhook (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_gitlab_delete_webhook_success() {
    let server = MockServer::start().await;

    Mock::given(method("DELETE"))
        .and(path("/api/v4/projects/group%2Fproject/hooks/99"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let result = client.delete_webhook("group/project", 99).await;

    assert!(result.is_ok());
}

#[tokio::test]
async fn test_gitlab_delete_webhook_404() {
    let server = MockServer::start().await;

    Mock::given(method("DELETE"))
        .and(path("/api/v4/projects/group%2Fproject/hooks/999"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "test-token");
    let result = client.delete_webhook("group/project", 999).await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::NotFound { provider, .. } => assert_eq!(provider, "gitlab"),
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

// ===========================================================================
// Serialization round-trips
// ===========================================================================

#[test]
fn test_repo_info_serialization_round_trip() {
    let info = oxploy_providers::gitlab::RepoInfo {
        path_with_namespace: "group/project".to_owned(),
        visibility: "private".to_owned(),
        default_branch: "main".to_owned(),
        description: Some("A project".to_owned()),
        http_url_to_repo: "https://gitlab.com/group/project.git".to_owned(),
        ssh_url_to_repo: "git@gitlab.com:group/project.git".to_owned(),
    };

    let json = serde_json::to_string(&info).expect("serialize");
    let deserialized: oxploy_providers::gitlab::RepoInfo =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.path_with_namespace, "group/project");
    assert_eq!(deserialized.visibility, "private");
}
