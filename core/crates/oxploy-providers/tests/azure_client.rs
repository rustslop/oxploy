#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The Azure DevOps client against a fake host, and the service hook payload.

use oxploy_providers::azure::{AzureDevOpsClient, clone_url, parse_push, repository_key};
use oxploy_providers::connection::Refusal;
use serde_json::json;
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BASIC: &str = "Basic OnBhdC1zZWNyZXQ=";

fn client(server: &MockServer) -> AzureDevOpsClient {
    let http =
        reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    AzureDevOpsClient::new(&format!("{}/org/", server.uri()), "pat-secret", http)
}

#[tokio::test]
async fn projects_follow_the_continuation_token_and_send_basic_auth() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .and(header("authorization", BASIC))
        .and(query_param_is_missing("continuationToken"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ms-continuationtoken", "next")
                .set_body_json(json!({"value": [{"id": "1", "name": "One"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .and(query_param("continuationToken", "next"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"value": [{"id": "2", "name": "Two"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let names: Vec<String> =
        client(&server).list_projects().await.unwrap().into_iter().map(|p| p.name).collect();

    assert_eq!(names, ["One", "Two"]);
    for request in server.received_requests().await.unwrap() {
        assert!(!request.url.as_str().contains("pat-secret"), "token in a URL: {}", request.url);
    }
}

#[tokio::test]
async fn repositories_branches_and_changed_files_are_read() {
    let server = MockServer::start().await;
    Mock::given(path("/org/_apis/git/repositories"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [{
            "id": "r1", "name": "api", "defaultBranch": "refs/heads/main",
            "project": {"name": "My Project"},
            "remoteUrl": "https://dev.azure.com/org/My%20Project/_git/api"
        }]})))
        .mount(&server)
        .await;
    Mock::given(path("/org/My%20Project/_apis/git/repositories/api/refs"))
        .and(query_param("filter", "heads/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [
            {"name": "refs/heads/main", "objectId": "aa"},
            {"name": "refs/heads/feature/x", "objectId": "bb"}
        ]})))
        .mount(&server)
        .await;
    Mock::given(path("/org/My%20Project/_apis/git/repositories/api/diffs/commits"))
        .and(query_param("baseVersion", "aa"))
        .and(query_param("targetVersion", "bb"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "allChangesIncluded": true,
            "changes": [
                {"item": {"path": "/web", "isFolder": true}},
                {"item": {"path": "/web/a.ts"}}
            ]
        })))
        .mount(&server)
        .await;
    let client = client(&server);

    let repositories = client.list_repositories(None).await.unwrap();
    assert_eq!(repositories[0].project, "My Project");
    assert_eq!(repositories[0].default_branch.as_deref(), Some("main"));

    let branches: Vec<String> = client
        .list_branches("My Project", "api")
        .await
        .unwrap()
        .into_iter()
        .map(|b| b.name)
        .collect();
    assert_eq!(branches, ["main", "feature/x"]);

    let files = client.changed_files("My Project", "api", "aa", "bb").await.unwrap();
    assert_eq!(files, Some(vec!["web/a.ts".to_owned()]));
}

#[tokio::test]
async fn a_sign_in_page_or_redirect_is_a_refused_token_and_is_not_followed() {
    for status in [203, 302] {
        let server = MockServer::start().await;
        Mock::given(path("/org/_apis/git/repositories"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("location", format!("{}/signin", server.uri()).as_str()),
            )
            .mount(&server)
            .await;

        let failure = client(&server).check_connection().await.unwrap_err();
        assert_eq!(failure.kind, Refusal::ExpiredToken, "{status}");
        assert!(client(&server).list_repositories(None).await.is_err(), "{status}");
        let seen = server.received_requests().await.unwrap();
        assert!(seen.iter().all(|r| r.url.path() != "/signin"), "{status}: followed");
    }
}

#[tokio::test]
async fn a_refusal_never_repeats_the_token() {
    let server = MockServer::start().await;
    Mock::given(path("/org/_apis/git/repositories"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"message": "bad credential pat-secret"})),
        )
        .mount(&server)
        .await;

    let failure = client(&server).check_connection().await.unwrap_err();
    assert!(!failure.detail.contains("pat-secret"), "{}", failure.detail);
    let error = client(&server).list_repositories(None).await.unwrap_err();
    assert!(!error.to_string().contains("pat-secret"), "{error}");
    assert!(!format!("{:?}", client(&server)).contains("pat-secret"));
}

#[test]
fn push_payload_keeps_branches_and_drops_tags_and_deletions() {
    let zero = "0".repeat(40);
    let payload = json!({"eventType": "git.push", "resource": {
        "refUpdates": [
            {"name": "refs/heads/main", "oldObjectId": "aa", "newObjectId": "bb"},
            {"name": "refs/heads/new", "oldObjectId": zero, "newObjectId": "cc"},
            {"name": "refs/tags/v1", "oldObjectId": zero, "newObjectId": "dd"},
            {"name": "refs/heads/gone", "oldObjectId": "ee", "newObjectId": zero}
        ],
        "commits": [{"commitId": "bb", "comment": "fix it"}],
        "repository": {
            "name": "api", "project": {"name": "My Project"},
            "remoteUrl": "https://dev.azure.com/org/My%20Project/_git/api"
        }
    }});

    let push = parse_push(&payload).unwrap();

    let branches: Vec<&str> = push.updates.iter().map(|u| u.branch.as_str()).collect();
    assert_eq!(branches, ["main", "new"]);
    assert_eq!(push.updates[0].message, "fix it");
    assert_eq!(push.updates[0].old_commit.as_deref(), Some("aa"));
    assert_eq!(push.updates[1].old_commit, None);
    assert!(parse_push(&json!({"resource": {"repository": {}}})).is_none());
}

#[test]
fn one_repository_has_one_key_however_it_is_addressed() {
    let key = repository_key("https://dev.azure.com/Org/My%20Project/_git/api");
    assert!(key.is_some());
    for other in [
        "https://org@dev.azure.com/org/My%20Project/_git/API",
        "https://org.visualstudio.com/My%20Project/_git/api",
        "https://org.visualstudio.com/DefaultCollection/My%20Project/_git/api",
    ] {
        assert_eq!(repository_key(other), key, "{other}");
    }
    assert_ne!(repository_key("https://dev.azure.com/other/My%20Project/_git/api"), key);
    assert_eq!(
        clone_url("https://dev.azure.com/org/", "My Project", "api"),
        "https://dev.azure.com/org/My%20Project/_git/api"
    );
}
