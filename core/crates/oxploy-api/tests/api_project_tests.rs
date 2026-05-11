//! Integration tests for API routers.
//!
//! Tests the full HTTP stack: router construction, request handling,
//! response serialization, and error cases.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;

/// Helper: extract body text from a response.
async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Build a `Router<()>` suitable for `tower::ServiceExt::oneshot`.
fn into_service(state: AppState) -> axum::Router {
    routers::build_api_v1(state.clone()).with_state(state)
}

/// Helper: send a GET request and return (status, body text).
async fn get(state: AppState, uri: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Helper: send a POST request with JSON body and return (status, body text).
async fn post(state: AppState, uri: &str, json: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Helper: send a DELETE request and return (status, body text).
async fn delete(state: AppState, uri: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("DELETE")
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    AppState::new(db, AppConfig::default())
}

/// Helper: create a user via the API and return the user ID.
async fn create_user_via_api(state: AppState) -> String {
    let (status, body) = post(
        state,
        "/users",
        r#"{"email":"setup@example.com","password":"secret123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create user: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Helper: create a user + organization via the API and return the org ID.
async fn create_org_via_api(state: AppState) -> String {
    let user_id = create_user_via_api(state.clone()).await;
    let (status, body) = post(
        state,
        "/organizations",
        &format!(r#"{{"name":"Test Org","owner_id":"{user_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create org: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

// ── Organization Tests ─────────────────────────────────────────────────

#[tokio::test]
async fn test_create_organization() {
    let state = make_state().await;

    let (status, body) = post(
        state.clone(),
        "/users",
        r#"{"email":"org-test@example.com","password":"secret123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create user body: {body}");
    let user: serde_json::Value = serde_json::from_str(&body).unwrap();
    let user_id = user["id"].as_str().unwrap();

    let (status, body) = post(
        state.clone(),
        "/organizations",
        &format!(r#"{{"name":"Test Org","owner_id":"{user_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let org: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(org["name"], "Test Org");
    assert_eq!(org["owner_id"], user_id);
}

#[tokio::test]
async fn test_get_organization_not_found() {
    let state = make_state().await;
    let (status, _) = get(state, "/organizations/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Project Tests ──────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_projects_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/projects").await;
    assert_eq!(status, StatusCode::OK);
    let projects: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(projects.is_empty());
}

#[tokio::test]
async fn test_create_and_get_project() {
    let state = make_state().await;
    let org_id = create_org_via_api(state.clone()).await;

    let (status, body) = post(
        state.clone(),
        "/projects",
        &format!(r#"{{"name":"My Project","organization_id":"{org_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let project: serde_json::Value = serde_json::from_str(&body).unwrap();
    let project_id = project["id"].as_str().unwrap();
    assert_eq!(project["name"], "My Project");

    let (status, body) = get(state.clone(), &format!("/projects/{project_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let fetched: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(fetched["name"], "My Project");
}

#[tokio::test]
async fn test_get_project_not_found() {
    let state = make_state().await;
    let (status, _) = get(state, "/projects/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_delete_project() {
    let state = make_state().await;
    let org_id = create_org_via_api(state.clone()).await;

    let (status, body) = post(
        state.clone(),
        "/projects",
        &format!(r#"{{"name":"To Delete","organization_id":"{org_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create project: {body}");
    let project_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = delete(state.clone(), &format!("/projects/{project_id}")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = get(state, &format!("/projects/{project_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Server Tests ───────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_servers_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/servers").await;
    assert_eq!(status, StatusCode::OK);
    let servers: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(servers.is_empty());
}

#[tokio::test]
async fn test_get_server_not_found() {
    let state = make_state().await;
    let (status, _) = get(state, "/servers/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Deployment Tests ───────────────────────────────────────────────────

#[tokio::test]
async fn test_list_deployments() {
    let state = make_state().await;
    let (status, body) = get(state, "/deployments").await;
    assert_eq!(status, StatusCode::OK);
    let deployments: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(deployments.is_empty());
}

#[tokio::test]
async fn test_get_deployment_not_found() {
    let state = make_state().await;
    let (status, _) = get(state, "/deployments/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Schedule Tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_schedules_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/schedules").await;
    assert_eq!(status, StatusCode::OK);
    let schedules: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(schedules.is_empty());
}

// ── Registry Tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_registries_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/registry").await;
    assert_eq!(status, StatusCode::OK);
    let registries: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(registries.is_empty());
}

// ── Domain Tests ───────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_domains_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/domains").await;
    assert_eq!(status, StatusCode::OK);
    let domains: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert!(domains.is_empty());
}
