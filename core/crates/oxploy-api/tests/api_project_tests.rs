#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests for API routers.
//!
//! Tests the full HTTP stack: router construction, request handling,
//! response serialization, and error cases.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::db::create_test_db_infra;

/// Helper: extract body text from a response.
async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Build a `Router<()>` suitable for `tower::ServiceExt::oneshot`.
fn into_service(state: AppState) -> axum::Router {
    routers::build_api_v1(&state).with_state(state)
}

/// Helper: send a GET request with auth cookie and return (status, body text).
async fn get(state: AppState, uri: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .uri(uri)
        .header("cookie", &format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Helper: send a POST request with auth cookie and JSON body.
async fn post(state: AppState, uri: &str, json: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("cookie", &format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Helper: send a PATCH request with auth cookie and JSON body.
async fn patch(state: AppState, uri: &str, json: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("PATCH")
        .uri(uri)
        .header("content-type", "application/json")
        .header("cookie", &format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Helper: send a DELETE request with auth cookie.
async fn delete(state: AppState, uri: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("DELETE")
        .uri(uri)
        .header("cookie", &format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Token used for test auth. We store a SHA-256 hash of this in the session table.
const AUTH_TOKEN: &str = "test-session-token-for-integration-tests";

/// Create a test AppState with an admin user and authenticated session.
async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

/// Create a test AppState with infra schema, admin user, and authenticated session.
async fn make_state_infra() -> AppState {
    let db = create_test_db_infra().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

/// Insert an admin user and a session (token hash) directly into the DB.
async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();
    let user_id = "test-admin-user-id";

    let user = oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@test.com".to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set("admin".to_string()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        license_key: Set(None),
        is_valid_enterprise_license: Set(false),
        stripe_customer_id: Set(None),
        stripe_subscription_id: Set(None),
        servers_quantity: Set(0),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        trusted_origins: Set(None),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
    };
    user.insert(db).await.expect("failed to create test admin user");

    let token_hash = hash_session_token(AUTH_TOKEN);
    let session = oxploy_infra::db::entities::session::ActiveModel {
        id: Set("test-session-id".to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(token_hash),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    };
    session.insert(db).await.expect("failed to create test session");
}

/// Helper: create a user via the API and return the user ID.
async fn create_user_via_api(state: AppState, email: &str) -> String {
    let (status, body) =
        post(state, "/users", &format!(r#"{{"email":"{email}","password":"secret123"}}"#)).await;
    assert_eq!(status, StatusCode::OK, "create user: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"].as_str().unwrap().to_string()
}

/// Helper: create a user + organization via the API and return the org ID.
async fn create_org_via_api(state: AppState) -> String {
    let user_id = create_user_via_api(state.clone(), "setup@example.com").await;
    let (status, body) =
        post(state, "/organizations", &format!(r#"{{"name":"Test Org","owner_id":"{user_id}"}}"#))
            .await;
    assert_eq!(status, StatusCode::OK, "create org: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"].as_str().unwrap().to_string()
}

/// Helper: create full chain user → org → project and return the project ID.
async fn create_project_via_api(state: AppState, name: &str) -> String {
    let org_id = create_org_via_api(state.clone()).await;
    let (status, body) =
        post(state, "/projects", &format!(r#"{{"name":"{name}","organization_id":"{org_id}"}}"#))
            .await;
    assert_eq!(status, StatusCode::OK, "create project: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"].as_str().unwrap().to_string()
}

/// Helper: create an environment under a project and return the environment ID.
async fn create_env_via_api(state: AppState, project_id: &str, name: &str) -> String {
    let (status, body) = post(
        state,
        &format!("/projects/{project_id}/environments"),
        &format!(r#"{{"name":"{name}","project_id":"{project_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create env: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"].as_str().unwrap().to_string()
}

// ── User Tests ─────────────────────────────────────────────────────────

#[tokio::test]
async fn test_create_and_get_user() {
    let state = make_state().await;
    let (status, body) =
        post(state.clone(), "/users", r#"{"email":"alice@example.com","password":"hunter22"}"#)
            .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let user: serde_json::Value = serde_json::from_str(&body).unwrap();
    let user_id = user["id"].as_str().unwrap();
    assert_eq!(user["email"], "alice@example.com");

    let (status, body) = get(state.clone(), &format!("/users/{user_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let fetched: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(fetched["email"], "alice@example.com");
}

#[tokio::test]
async fn test_list_users() {
    let state = make_state().await;
    post(state.clone(), "/users", r#"{"email":"a@b.com","password":"password123"}"#).await;
    post(state.clone(), "/users", r#"{"email":"c@d.com","password":"password123"}"#).await;

    let (status, body) = get(state, "/users").await;
    assert_eq!(status, StatusCode::OK);
    let users: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    // Admin user + 2 created = 3
    assert!(users.len() >= 3);
}

#[tokio::test]
async fn test_update_user() {
    let state = make_state().await;
    let (_, body) =
        post(state.clone(), "/users", r#"{"email":"up@example.com","password":"password123"}"#)
            .await;
    let user_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = patch(
        state.clone(),
        &format!("/users/{user_id}"),
        r#"{"first_name":"Updated","last_name":"Name"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let updated: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updated["first_name"], "Updated");
    assert_eq!(updated["last_name"], "Name");
}

#[tokio::test]
async fn test_delete_user() {
    let state = make_state().await;
    let (_, body) =
        post(state.clone(), "/users", r#"{"email":"del@example.com","password":"password123"}"#)
            .await;
    let user_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = delete(state.clone(), &format!("/users/{user_id}")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = get(state, &format!("/users/{user_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Organization Tests ─────────────────────────────────────────────────

#[tokio::test]
async fn test_create_organization() {
    let state = make_state().await;

    let (status, body) =
        post(state.clone(), "/users", r#"{"email":"org-test@example.com","password":"secret123"}"#)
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
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let projects = resp["data"].as_array().unwrap();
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
async fn test_update_project() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Original").await;

    let (status, body) =
        patch(state.clone(), &format!("/projects/{project_id}"), r#"{"name":"Renamed"}"#).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let updated: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updated["name"], "Renamed");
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

// ── Environment Tests ──────────────────────────────────────────────────

#[tokio::test]
async fn test_create_and_list_environments() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Env Project").await;

    let env_id = create_env_via_api(state.clone(), &project_id, "staging").await;
    assert!(!env_id.is_empty());

    let (status, body) = get(state, &format!("/projects/{project_id}/environments")).await;
    assert_eq!(status, StatusCode::OK);
    let envs: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    // Auto-created "production" + explicitly created "staging" = 2
    assert_eq!(envs.len(), 2);
    assert!(envs.iter().any(|e| e["name"] == "staging"));
    assert!(envs.iter().any(|e| e["name"] == "production"));
}

// ── Application Tests ──────────────────────────────────────────────────

#[tokio::test]
async fn test_create_and_get_application() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "App Project").await;

    let (status, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"My App","project_id":"{project_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    let app_id = app["id"].as_str().unwrap();
    assert_eq!(app["name"], "My App");

    let (status, body) = get(state.clone(), &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let fetched: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(fetched["name"], "My App");
}

#[tokio::test]
async fn test_list_applications_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/applications").await;
    assert_eq!(status, StatusCode::OK);
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let apps = resp["data"].as_array().unwrap();
    assert!(apps.is_empty());
}

#[tokio::test]
async fn test_delete_application() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Del App Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"Bye App","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = delete(state.clone(), &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = get(state, &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_application_deploy() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Deploy Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"Deployable","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/deploy"), "{}").await;
    assert_eq!(status, StatusCode::OK, "deploy body: {body}");
    let result: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(result["status"], "running");
    assert!(result["deploymentId"].is_string());
}

#[tokio::test]
async fn test_application_stop_and_start() {
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "StartStop Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"Toggle","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::OK);

    let (_, body) = get(state.clone(), &format!("/applications/{app_id}")).await;
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(app["application_status"].as_str().unwrap().contains("idle"));

    let (status, _) = post(state.clone(), &format!("/applications/{app_id}/start"), "{}").await;
    assert_eq!(status, StatusCode::OK);

    let (_, body) = get(state, &format!("/applications/{app_id}")).await;
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(app["application_status"].as_str().unwrap().contains("running"));
}

// ── Server Tests ───────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_servers_empty() {
    let state = make_state().await;
    let (status, body) = get(state, "/servers").await;
    assert_eq!(status, StatusCode::OK);
    let servers: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body).unwrap()
        ["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(servers.is_empty());
}

#[tokio::test]
async fn test_create_and_get_server() {
    let state = make_state().await;
    let org_id = create_org_via_api(state.clone()).await;
    let (status, body) = post(
        state.clone(),
        "/servers",
        &format!(r#"{{"name":"my-server","ip_address":"10.0.0.1","username":"root","organization_id":"{org_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let server: serde_json::Value = serde_json::from_str(&body).unwrap();
    let server_id = server["id"].as_str().unwrap();
    assert_eq!(server["name"], "my-server");
    assert_eq!(server["ip_address"], "10.0.0.1");

    let (status, body) = get(state.clone(), &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let fetched: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(fetched["name"], "my-server");
}

#[tokio::test]
async fn test_update_server() {
    let state = make_state().await;
    let org_id = create_org_via_api(state.clone()).await;
    let (_, body) = post(
        state.clone(),
        "/servers",
        &format!(r#"{{"name":"orig","ip_address":"1.2.3.4","username":"admin","organization_id":"{org_id}"}}"#),
    )
    .await;
    let server_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = patch(
        state.clone(),
        &format!("/servers/{server_id}"),
        r#"{"name":"renamed","username":"deploy"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let updated: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updated["name"], "renamed");
    assert_eq!(updated["username"], "deploy");
}

#[tokio::test]
async fn test_delete_server() {
    let state = make_state().await;
    let org_id = create_org_via_api(state.clone()).await;
    let (_, body) = post(
        state.clone(),
        "/servers",
        &format!(r#"{{"name":"bye","ip_address":"9.8.7.6","username":"root","organization_id":"{org_id}"}}"#),
    )
    .await;
    let server_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, _) = delete(state.clone(), &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = get(state, &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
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
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let deployments = resp["data"].as_array().unwrap();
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
    let schedules: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body)
        .unwrap()["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(schedules.is_empty());
}

// ── Registry Tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_registries_empty() {
    let state = make_state_infra().await;
    let (status, body) = get(state, "/registry").await;
    assert_eq!(status, StatusCode::OK, "response body: {body}");
    let registries: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body)
        .unwrap()["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(registries.is_empty());
}

// ── Domain Tests ───────────────────────────────────────────────────────

#[tokio::test]
#[ignore = "domain table uses Postgres-specific enum types; test with real DB"]
async fn test_list_domains_empty() {
    let state = make_state_infra().await;
    let (status, body) = get(state, "/domains").await;
    assert_eq!(status, StatusCode::OK);
    let domains: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body).unwrap()
        ["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(domains.is_empty());
}
