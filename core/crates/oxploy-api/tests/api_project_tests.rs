#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests for API routers.
//!
//! Tests the full HTTP stack: router construction, request handling,
//! response serialization, and error cases.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::db::create_test_db_infra;
use oxploy_test_support::skip_without_database;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Helper: extract body text from a response.
async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Build a `Router<()>` suitable for `tower::ServiceExt::oneshot`.
fn into_service(state: AppState) -> axum::Router {
    routers::build_api_v1(&state).with_state(state)
}

/// Login without the governor layer: oneshot requests carry no peer IP, so
/// SmartIpKeyExtractor cannot build a rate-limit key ("Unable To Extract
/// Key!" 500). The live login path IS rate-limited; this helper only strips
/// that layer for the assertion.
async fn post_login(state: AppState, json: &str) -> (StatusCode, String) {
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state);
    let req = Request::builder()
        .method("POST")
        .uri("/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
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

/// Helper: send a PUT request with auth cookie and JSON body.
async fn put(state: AppState, uri: &str, json: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("PUT")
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
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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

// Delete-consistency convention: DELETE on a missing id answers 404
// problem+json, never 200 ok:true (run-6 fixer nit; round-5 follow-up
// extends the sweep across more resources, split by harness schema:
// core hosts schedule, infra hosts registry/ssh-key/notification/domain).
#[tokio::test]
async fn test_delete_missing_id_returns_404_problem_json() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    for uri in [
        "/users/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/projects/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/servers/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/deployments/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/schedules/01AAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        let (status, body) = delete(state.clone(), uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "DELETE {uri} body: {body}");
        let problem: serde_json::Value = serde_json::from_str(&body)
            .unwrap_or_else(|e| panic!("DELETE {uri} not problem+json: {e} — body: {body}"));
        assert_eq!(problem["status"], 404, "DELETE {uri} body: {body}");
        assert_eq!(problem["title"], "Not Found", "DELETE {uri} body: {body}");
    }
}

/// Same convention against the infra-schema tables (registry, ssh-keys,
/// notifications and domains live in the infra schema, not the core one).
#[tokio::test]
async fn test_delete_missing_id_infra_schema_returns_404() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_infra().await;
    for uri in [
        "/registry/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/ssh-keys/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/notifications/01AAAAAAAAAAAAAAAAAAAAAAAA",
        "/domains/01AAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        let (status, body) = delete(state.clone(), uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "DELETE {uri} body: {body}");
        let problem: serde_json::Value = serde_json::from_str(&body)
            .unwrap_or_else(|e| panic!("DELETE {uri} not problem+json: {e} — body: {body}"));
        assert_eq!(problem["status"], 404, "DELETE {uri} body: {body}");
        assert_eq!(problem["title"], "Not Found", "DELETE {uri} body: {body}");
    }
}

// ── Organization Tests ─────────────────────────────────────────────────

#[tokio::test]
async fn test_create_organization() {
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, _) = get(state, "/organizations/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Project Tests ──────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_projects_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = get(state, "/projects").await;
    assert_eq!(status, StatusCode::OK);
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let projects = resp["data"].as_array().unwrap();
    assert_eq!(projects.len(), 0);
}

#[tokio::test]
async fn test_create_and_get_project() {
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, _) = get(state, "/projects/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_delete_project() {
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Env Project").await;

    let env_id = create_env_via_api(state.clone(), &project_id, "staging").await;
    assert_ne!(env_id, "");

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
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "App Project").await;

    let (status, body) = post(
        state.clone(),
        "/applications",
        // J-22: create names must be docker-safe slugs (BE validates).
        &format!(r#"{{"name":"my-app","project_id":"{project_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    let app_id = app["id"].as_str().unwrap();
    assert_eq!(app["name"], "my-app");

    let (status, body) = get(state.clone(), &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let fetched: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(fetched["name"], "my-app");
}

#[tokio::test]
async fn test_list_applications_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = get(state, "/applications").await;
    assert_eq!(status, StatusCode::OK);
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let apps = resp["data"].as_array().unwrap();
    assert_eq!(apps.len(), 0);
}

#[tokio::test]
async fn test_delete_application() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Del App Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"bye-app","project_id":"{project_id}"}}"#),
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

/// J-22: application names that would smuggle docker CLI flags or
/// metacharacters are rejected with 400 and nothing is created.
#[tokio::test]
async fn test_application_create_rejects_invalid_name() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Name Guard Project").await;

    for bad in ["--evil", "-flag", "Bad Name", "app;rm", "Upper"] {
        let (status, body) = post(
            state.clone(),
            "/applications",
            &format!(r#"{{"name":"{bad}","project_id":"{project_id}"}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "name {bad:?}: {body}");
    }

    // Nothing leaked into the database.
    let (_, body) = get(state.clone(), "/applications").await;
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(resp["data"].as_array().unwrap().len(), 0);
}

/// J-22: compose names go through the same docker-argv validation.
#[tokio::test]
async fn test_compose_create_rejects_invalid_name() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = post(
        state.clone(),
        "/compose",
        r#"{"name":"-flag","project_id":"01J000000000000000000000000"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
}

/// J-4: DELETE /applications/{id} removes the live Traefik dynamic config
/// file (the swarm-service half needs a swarm manager; on this daemon
/// remove_service reports 503/404 and is skipped — the yml must still go).
#[tokio::test]
async fn test_application_delete_removes_traefik_dynamic_config() {
    if skip_without_database().await {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut state = make_state().await;
    state.config = std::sync::Arc::new(oxploy_api::state::AppConfig {
        data_dir: tmp.path().display().to_string(),
        ..oxploy_api::state::AppConfig::default()
    });

    let project_id = create_project_via_api(state.clone(), "Teardown Project").await;
    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"yml-app","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Materialize the dynamic config (PUT writes `{data_dir}/traefik/
    // dynamic/{app_name}.yml` via write_app_config_raw — the GET endpoint
    // only reads).
    let (status, _) = put(
        state.clone(),
        &format!("/applications/{app_id}/traefik-config"),
        r#"{"traefik_config":"routers: {}\n"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let yml = tmp.path().join("traefik").join("dynamic").join("yml-app.yml");
    assert!(yml.exists(), "dynamic config should exist before delete");

    let (status, body) = delete(state.clone(), &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::OK, "delete body: {body}");
    assert!(!yml.exists(), "dynamic config must be removed by DELETE");
}

#[tokio::test]
async fn test_application_deploy() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Deploy Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"deployable","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/deploy"), "{}").await;
    // A deploy is long work: the API answers 202 with the deployment and its
    // job (P02), not 200 with a service already running.
    assert_eq!(status, StatusCode::ACCEPTED, "deploy body: {body}");
    let result: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(result["status"], "queued");
    assert!(result["deploymentId"].is_string());
    assert!(result["job_id"].is_string());
}

/// Whether the Docker daemon behind this client actually answers.
///
/// Audit 1: the stop/start test used to infer "daemon present" from
/// `DockerClient::connect_defaults().is_ok()`, but bollard's constructors
/// never contact the daemon — on a host whose socket exists while the
/// daemon is dead, that inference expected 200 from stop/start while the
/// handlers honestly answered 500 (D-13), a false red. A ping is the
/// cheapest request that proves reachability, and it targets the same
/// client the handlers use, so expectations cannot diverge from what the
/// handlers actually experience.
async fn daemon_reachable(client: &oxploy_infra::docker::DockerClient) -> bool {
    client.ping().await.is_ok()
}

#[tokio::test]
async fn test_application_stop_and_start() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "StartStop Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"toggle","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // With a reachable Docker daemon (CI), inspect answers 404/503 — no Swarm
    // service — and the handlers record the status change (200). With no
    // daemon answering, "no service exists" cannot be proven, so stop/start
    // fail honestly with 500 instead of a fake success (D-13), and the status
    // stays untouched. Assert whichever world this machine is in. Presence is
    // ping-verified on the state's own client (see `daemon_reachable`):
    // construction alone proves nothing — a host whose socket exists while
    // its daemon is dead used to be mistaken for CI, reddening this test
    // against the handlers' honest 500.
    let local_ctx = state.resolve_server(None).await.expect("local server context");
    let daemon_present = daemon_reachable(local_ctx.docker()).await;
    local_ctx.close().await;
    let expected = if daemon_present { StatusCode::OK } else { StatusCode::INTERNAL_SERVER_ERROR };
    let expected_status = if daemon_present { "running" } else { "idle" };

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, expected, "stop body: {body}");

    let (_, body) = get(state.clone(), &format!("/applications/{app_id}")).await;
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(app["application_status"].as_str().unwrap().contains("idle"));

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/start"), "{}").await;
    assert_eq!(status, expected, "start body: {body}");

    let (_, body) = get(state, &format!("/applications/{app_id}")).await;
    let app: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(app["application_status"].as_str().unwrap().contains(expected_status));
}

/// Audit 1 regression: daemon-presence detection must be ping-based.
///
/// `connect_without_daemon()` constructs a client aimed at the discard
/// port — the exact shape of the world that broke the stop/start test
/// above: the endpoint could be targeted (so the old
/// `connect_defaults().is_ok()` inference said "daemon present" and
/// expected 200) while no daemon answered (so the handlers honestly
/// return 500, D-13) — a false red. Detection over such a client must
/// report unreachable, and both handlers must keep failing honestly in
/// that world.
#[tokio::test]
async fn stop_start_expectations_cannot_diverge_when_the_daemon_is_dead() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    let dead_docker = oxploy_infra::docker::DockerClient::connect_without_daemon()
        .expect("the discard-port client always constructs");
    state.set_local_docker(dead_docker.clone());

    assert!(
        !daemon_reachable(&dead_docker).await,
        "a constructed client is not proof of a reachable daemon"
    );

    let project_id = create_project_via_api(state.clone(), "Dead Daemon Project").await;
    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"dead-daemon","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "stop body: {body}");

    let (status, body) = post(state, &format!("/applications/{app_id}/start"), "{}").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "start body: {body}");
}

// ── Stop and start against a daemon that fails on the service ──────────
//
// Audit 3: the smoke of P01.S14 saw `POST /applications/{id}/stop` answer
// 500 from a daemon that was up, and nothing recorded what the daemon had
// said. These tests stand a daemon on a local port that fails as told, and
// remember every request it was asked.

/// What the stand-in daemon answers to one request.
#[derive(Clone, Copy)]
enum Reply {
    /// A service whose spec is at this version index.
    Service(u64),
    /// An update taken.
    Updated,
    /// A failure, with the status the daemon gives and its message.
    Fails(u16, &'static str),
}

/// A Docker daemon that answers what it is told, and remembers what it was
/// asked.
#[derive(Default)]
struct Daemon {
    /// What `GET /services/{name}` answers next; the last answer repeats.
    inspects: Mutex<VecDeque<Reply>>,
    /// What `POST /services/{name}/update` answers next; the last answer
    /// repeats.
    updates: Mutex<VecDeque<Reply>>,
    /// Every request so far, as `METHOD path?query`.
    asked: Mutex<Vec<String>>,
}

impl Daemon {
    /// A daemon that answers `inspects` and `updates` to the service, in
    /// order.
    fn new(inspects: &[Reply], updates: &[Reply]) -> Self {
        Self {
            inspects: Mutex::new(inspects.iter().copied().collect()),
            updates: Mutex::new(updates.iter().copied().collect()),
            asked: Mutex::new(Vec::new()),
        }
    }

    /// What it has been asked so far.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// What `GET /services/{name}` answers next: the first of the line, or
    /// the last one again.
    fn inspect_next(&self) -> Reply {
        let mut line = self.inspects.lock().unwrap();
        if line.len() > 1 { line.pop_front().unwrap() } else { line.front().copied().unwrap() }
    }
}

/// A failure of the daemon that says nothing about the service: not that it
/// is absent, and not that the daemon is no Swarm manager.
const DAEMON_FAILED: &str = "a failure of the daemon that says nothing about the service";

/// What a Swarm manager answers an update built on a version it has moved
/// past since the service was read.
const OUT_OF_SEQUENCE: &str = "rpc error: code = InvalidArgument desc = update out of sequence";

/// The next answer of the daemon, as a response.
fn reply(next: Reply, service: &str) -> axum::response::Response {
    match next {
        Reply::Service(index) => axum::Json(serde_json::json!({
            "ID": service,
            "Version": {"Index": index},
            "Spec": {"Name": service}
        }))
        .into_response(),
        Reply::Updated => axum::Json(serde_json::json!({"Warnings": null})).into_response(),
        Reply::Fails(code, message) => (
            StatusCode::from_u16(code).unwrap(),
            axum::Json(serde_json::json!({"message": message})),
        )
            .into_response(),
    }
}

async fn daemon_inspect(
    axum::extract::State(daemon): axum::extract::State<Arc<Daemon>>,
    uri: axum::http::Uri,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> axum::response::Response {
    let asked = uri.path_and_query().map_or("", |part| part.as_str()).to_owned();
    daemon.asked.lock().unwrap().push(format!("GET {asked}"));
    reply(daemon.inspect_next(), &name)
}

async fn daemon_update(
    axum::extract::State(daemon): axum::extract::State<Arc<Daemon>>,
    uri: axum::http::Uri,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> axum::response::Response {
    let asked = uri.path_and_query().map_or("", |part| part.as_str()).to_owned();
    daemon.asked.lock().unwrap().push(format!("POST {asked}"));
    let mut line = daemon.updates.lock().unwrap();
    let next =
        if line.len() > 1 { line.pop_front().unwrap() } else { line.front().copied().unwrap() };
    drop(line);
    reply(next, &name)
}

async fn daemon_other(
    axum::extract::State(daemon): axum::extract::State<Arc<Daemon>>,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> axum::response::Response {
    let part = uri.path_and_query().map_or("", |part| part.as_str()).to_owned();
    daemon.asked.lock().unwrap().push(format!("{} {part}", method.as_str().to_uppercase()));
    StatusCode::NOT_FOUND.into_response()
}

/// Stand the daemon on a local port, and return a client for it with the
/// daemon. bollard 0.20 sends `GET /services/{name}` with no version in
/// front: it joins the path onto the versioned address, which replaces it.
/// Anything else the client asks is remembered and answered 404.
async fn stand_in(daemon: Daemon) -> (oxploy_infra::docker::DockerClient, Arc<Daemon>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let daemon = Arc::new(daemon);
    let router = axum::Router::new()
        .route("/services/{name}", axum::routing::get(daemon_inspect))
        .route("/services/{name}/update", axum::routing::post(daemon_update))
        .fallback(daemon_other)
        .with_state(daemon.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = oxploy_infra::docker::DockerClient::connect_http(&addr.to_string()).unwrap();
    (client, daemon)
}

/// Create an application through the API: its id and its `app_name`, which
/// names the service as `oxploy-{app_name}`.
async fn application(state: AppState, name: &str) -> (String, String) {
    let project_id = create_project_via_api(state.clone(), "Stop Project").await;
    let (status, body) = post(
        state,
        "/applications",
        &format!(r#"{{"name":"{name}","project_id":"{project_id}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create application: {body}");
    let app = serde_json::from_str::<serde_json::Value>(&body).unwrap();
    let field = |key: &str| app[key].as_str().unwrap().to_owned();
    (field("id"), field("app_name"))
}

/// The application's recorded status.
async fn status_of(state: AppState, app_id: &str) -> String {
    let (status, body) = get(state, &format!("/applications/{app_id}")).await;
    assert_eq!(status, StatusCode::OK, "read application: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["application_status"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Audit 3: a stop answered 500 from a daemon that was up (P01.S14). A
/// daemon that fails on the service once, in a way that says nothing about
/// the service, is asked again: the stop and the start are taken, and each
/// second try is a new read of the service.
#[tokio::test]
async fn stop_and_start_ask_again_when_the_daemon_fails_on_the_service_once() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    let (docker, daemon) = stand_in(Daemon::new(
        &[Reply::Fails(500, DAEMON_FAILED), Reply::Service(7)],
        &[Reply::Updated],
    ))
    .await;
    state.set_local_docker(docker);
    let (app_id, app_name) = application(state.clone(), "flaky").await;
    let service = format!("oxploy-{app_name}");

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::OK, "stop: {body}");

    // The same failure before the start.
    daemon.inspects.lock().unwrap().push_front(Reply::Fails(500, DAEMON_FAILED));
    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/start"), "{}").await;
    assert_eq!(status, StatusCode::OK, "start: {body}");

    let read = format!("GET /services/{service}");
    let update = format!("POST /services/{service}/update?version=7&registryAuthFrom=spec");
    assert_eq!(
        daemon.asked(),
        [&read, &read, &read, &update, &read, &read, &read, &update].map(String::as_str),
        "the failed try reads once and is sent no update; the next reads the service, reads it \
         again to scale it, and sends the update"
    );
}

/// Audit 3: the read-modify-write of a scale. A Swarm manager answers an
/// update built on a version it has moved past since the read with `update
/// out of sequence`; the service is read again and the update carries the
/// version that read gave.
#[tokio::test]
async fn a_stale_update_is_read_again_and_sent_with_the_new_version() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    let (docker, daemon) = stand_in(Daemon::new(
        &[Reply::Service(7), Reply::Service(7), Reply::Service(8)],
        &[Reply::Fails(500, OUT_OF_SEQUENCE), Reply::Updated],
    ))
    .await;
    state.set_local_docker(docker);
    let (app_id, app_name) = application(state.clone(), "stale").await;
    let service = format!("oxploy-{app_name}");

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::OK, "stop: {body}");
    assert_eq!(
        daemon.asked(),
        [
            format!("GET /services/{service}"),
            format!("GET /services/{service}"),
            format!("POST /services/{service}/update?version=7&registryAuthFrom=spec"),
            format!("GET /services/{service}"),
            format!("GET /services/{service}"),
            format!("POST /services/{service}/update?version=8&registryAuthFrom=spec"),
        ]
    );
}

/// Audit 3: the tries are bounded and the failure stays honest (D-13). A
/// daemon that goes on failing is asked three times and never sent an
/// update, the third failure is the answer, and it is a 500 whose detail
/// says nothing, as every 500 does. What the daemon said goes to the log
/// instead, which the crate's unit test holds.
#[tokio::test]
async fn stop_gives_up_after_three_tries() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    let (docker, daemon) =
        stand_in(Daemon::new(&[Reply::Fails(500, DAEMON_FAILED)], &[Reply::Updated])).await;
    state.set_local_docker(docker);
    let (app_id, app_name) = application(state.clone(), "givesup").await;
    let service = format!("oxploy-{app_name}");
    let before = status_of(state.clone(), &app_id).await;

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "stop body: {body}");
    assert_eq!(
        body,
        r#"{"type":"https://docs.oxploy.dev/errors/internal-error","title":"Internal Error","status":500,"detail":"An unexpected error occurred"}"#
    );
    assert_eq!(daemon.asked(), vec![format!("GET /services/{service}"); 3]);
    assert_eq!(
        status_of(state, &app_id).await,
        before,
        "a stop that did not happen changes no status"
    );
}

/// A daemon that says there is no service is believed at once and not asked
/// again: 404, the service was never deployed, and 503, the daemon is no
/// Swarm manager. The stop records `idle` and the start `running`.
#[tokio::test]
async fn a_daemon_that_says_there_is_no_service_is_asked_once() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    let (docker, daemon) =
        stand_in(Daemon::new(&[Reply::Fails(404, "Error: No such service")], &[Reply::Updated]))
            .await;
    state.set_local_docker(docker);
    let (app_id, app_name) = application(state.clone(), "absent").await;
    let service = format!("oxploy-{app_name}");

    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/stop"), "{}").await;
    assert_eq!(status, StatusCode::OK, "stop body: {body}");
    assert_eq!(status_of(state.clone(), &app_id).await, "idle");

    daemon
        .inspects
        .lock()
        .unwrap()
        .push_front(Reply::Fails(503, "This node is not a swarm manager"));
    let (status, body) = post(state.clone(), &format!("/applications/{app_id}/start"), "{}").await;
    assert_eq!(status, StatusCode::OK, "start body: {body}");
    assert_eq!(status_of(state.clone(), &app_id).await, "running");

    assert_eq!(daemon.asked(), vec![format!("GET /services/{service}"); 2]);
}

// ── Server Tests ───────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_servers_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = get(state, "/servers").await;
    assert_eq!(status, StatusCode::OK);
    let servers: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body).unwrap()
        ["data"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(servers.len(), 0);
}

#[tokio::test]
async fn test_create_and_get_server() {
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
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
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, _) = get(state, "/servers/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Deployment Tests ───────────────────────────────────────────────────

#[tokio::test]
async fn test_list_deployments() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = get(state, "/deployments").await;
    assert_eq!(status, StatusCode::OK);
    let resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let deployments = resp["data"].as_array().unwrap();
    assert_eq!(deployments.len(), 0);
}

#[tokio::test]
async fn test_get_deployment_not_found() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, _) = get(state, "/deployments/nonexistent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Schedule Tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_schedules_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = get(state, "/schedules").await;
    assert_eq!(status, StatusCode::OK);
    let schedules: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body)
        .unwrap()["data"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(schedules.len(), 0);
}

// ── Registry Tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_registries_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_infra().await;
    let (status, body) = get(state, "/registry").await;
    assert_eq!(status, StatusCode::OK, "response body: {body}");
    let registries: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body)
        .unwrap()["data"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(registries.len(), 0);
}

// ── Domain Tests ───────────────────────────────────────────────────────

#[tokio::test]
async fn test_list_domains_empty() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_infra().await;
    let (status, body) = get(state, "/domains").await;
    assert_eq!(status, StatusCode::OK);
    let domains: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body).unwrap()
        ["data"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(domains.len(), 0);
}

// ── J-17 Scoping Tests (run 6) ─────────────────────────────────────────
//
// List handlers used to ignore their scoping params and paginate the whole
// table, mixing rows across projects. These tests prove project A's lists
// never leak project B's children.

/// Helper: create two projects (each with its own user + org + default env)
/// and return (project_a, project_b). Uses unique user emails per project —
/// the shared `create_org_via_api` helper hardcodes one email, which would
/// collide on the second user in the same in-memory DB.
async fn create_two_projects(state: &AppState) -> (String, String) {
    let mut projects = Vec::new();
    for name in ["proj-a", "proj-b"] {
        let user_id = create_user_via_api(state.clone(), &format!("{name}@example.com")).await;
        let (status, body) = post(
            state.clone(),
            "/organizations",
            &format!(r#"{{"name":"Org {name}","owner_id":"{user_id}"}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "create org: {body}");
        let org_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, body) = post(
            state.clone(),
            "/projects",
            &format!(r#"{{"name":"{name}","organization_id":"{org_id}"}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "create project: {body}");
        projects.push(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let b = projects.pop().unwrap();
    let a = projects.pop().unwrap();
    (a, b)
}

/// GET /projects/{projectId}/environments must only return that project's
/// environments (the audit's live-reproduced leak).
#[tokio::test]
async fn test_environments_list_scopes_to_project() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (a, b) = create_two_projects(&state).await;
    let env_a = create_env_via_api(state.clone(), &a, "env-a").await;

    let (status, body) = get(state.clone(), &format!("/projects/{a}/environments")).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let envs: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert!(
        envs.iter().all(|e| e["project_id"] == a.as_str()),
        "project A list must only contain project A's environments: {envs:?}"
    );
    assert!(envs.iter().any(|e| e["id"] == env_a.as_str()));

    let (status, body) = get(state, &format!("/projects/{b}/environments")).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let envs: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert!(
        envs.iter().all(|e| e["project_id"] == b.as_str()),
        "project B list must never leak project A's environments: {envs:?}"
    );
    assert!(envs.iter().all(|e| e["id"] != env_a.as_str()));
}

/// GET /applications?project_id=A must not return project B's applications.
#[tokio::test]
async fn test_applications_list_scopes_to_project() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (a, b) = create_two_projects(&state).await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"app-in-a","project_id":"{a}"}}"#),
    )
    .await;
    assert!(body.contains("app-in-a"), "create app in A: {body}");

    let (status, body) = get(state.clone(), &format!("/applications?project_id={a}")).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let apps: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert_eq!(apps.len(), 1, "project A should see exactly its app: {apps:?}");
    assert_eq!(apps[0]["name"], "app-in-a");

    let (status, body) = get(state.clone(), &format!("/applications?project_id={b}")).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let apps: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert!(apps.is_empty(), "project B must not see project A's app: {apps:?}");

    // Unfiltered list keeps the whole-table behavior.
    let (status, body) = get(state, "/applications").await;
    assert_eq!(status, StatusCode::OK);
    let apps: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert_eq!(apps.len(), 1, "unfiltered list still returns everything");
}

/// GET /projects?organization_id=org must not leak other orgs' projects.
#[tokio::test]
async fn test_projects_list_scopes_to_organization() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (a, _b) = create_two_projects(&state).await;

    // Each project got its own org; look up A's org from the project row.
    let (_, body) = get(state.clone(), &format!("/projects/{a}")).await;
    let org_a: String =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["organization_id"]
            .as_str()
            .unwrap()
            .to_string();

    let (status, body) = get(state, &format!("/projects?organization_id={org_a}")).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let projects: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&body)
        .unwrap()["data"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(projects.len(), 1, "org A should see exactly its project: {projects:?}");
    assert_eq!(projects[0]["id"], a.as_str());
}

// J-17/J-24 compose scoping + compose_content: covered by the unit test
// `compose_response_carries_compose_content_for_fe_editor` (compose.rs) and
// live verification. Historically NOT testable in this harness because the
// SQLite test database could not bind or decode the entity's sea-query Array
// column (`watch_paths: Option<Vec<String>>`) at all. P01.S01 moved the
// harness to real Postgres, removing that blocker; the remaining coverage is
// the `compose_raw_with_domain` E2E scenario (P01.S03).

// ── J-18 Regression Test (run 6) ───────────────────────────────────────

/// POST /rollbacks WITHOUT a version must succeed (version stays null).
/// Pre-fix, the NOT NULL constraint on rollback.version made this a 500.
#[tokio::test]
async fn test_create_rollback_without_version_succeeds() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let (status, body) = post(state.clone(), "/rollbacks", r#"{"deployment_id":"dep-1"}"#).await;
    assert_eq!(status, StatusCode::OK, "rollback without version must not fail (J-18): {body}");
    let rollback: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rollback["deployment_id"], "dep-1");
    assert!(rollback["version"].is_null(), "version must serialize as null");

    // Control: an explicit version round-trips.
    let (status, body) =
        post(state, "/rollbacks", r#"{"deployment_id":"dep-2","version":7}"#).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let rollback: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rollback["version"], 7);
}

// ── J-31 Regression Test (run 6) ───────────────────────────────────────

/// POST /applications with an unknown build_type must be rejected BEFORE
/// the row is inserted (pre-fix: 422-yet-inserted + duplicate-key 500 on
/// retry with the same name).
#[tokio::test]
async fn test_application_create_invalid_build_type_persists_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "J31 Project").await;

    let (status, body) = post(
        state.clone(),
        "/applications",
        &format!(
            r#"{{"name":"j31-app","project_id":"{project_id}","build_type":"bogus-build-type"}}"#
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "unknown build_type must 422: {body}");

    // The rejected row must NOT exist.
    let (_, body) = get(state, "/applications").await;
    let apps: Vec<serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["data"]
            .as_array()
            .unwrap()
            .clone();
    assert!(apps.is_empty(), "no row may survive the failed create: {apps:?}");
}

// ── J-34 Tests (run 6) ─────────────────────────────────────────────────

/// `update_deployment_status_with_error` persists the failure reason (J-34):
/// failed backups/deployments used to keep error_message NULL so the
/// deployments UI could not show why a job failed.
#[tokio::test]
async fn test_deployment_error_status_persists_error_message() {
    use oxploy_infra::db::entities::enums::DeploymentStatus;
    if skip_without_database().await {
        return;
    }

    let state = make_state().await;

    let dep = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        "Backup: j34-app".into(),
        "/tmp/j34/backup.log".into(),
        None,
        None,
    )
    .await
    .unwrap();
    assert!(dep.error_message.is_none());

    let updated = oxploy_infra::db::services::core::update_deployment_status_with_error(
        &state.db,
        &dep.deployment_id,
        DeploymentStatus::Error,
        Some("s3 upload failed: access denied".into()),
    )
    .await
    .unwrap();
    assert_eq!(updated.status, Some(DeploymentStatus::Error));
    assert_eq!(updated.error_message.as_deref(), Some("s3 upload failed: access denied"));
    assert!(updated.finished_at.is_some(), "terminal state stamps finished_at");

    // Plain status updates must not clobber a persisted failure reason.
    let updated = oxploy_infra::db::services::core::update_deployment_status(
        &state.db,
        &updated.deployment_id,
        DeploymentStatus::Done,
    )
    .await
    .unwrap();
    assert_eq!(updated.error_message.as_deref(), Some("s3 upload failed: access denied"));
}

// ── Round-6 fresh-eyes fixes ────────────────────────────────────────────

/// Fresh-eyes round 6 (major): the invite password sent to POST /users used
/// to be validated then silently discarded — the invited user could never
/// log in. It must now be hashed + stored, and PATCH /users/{id} password
/// must update the stored hash.
#[tokio::test]
async fn test_admin_created_user_password_allows_login_and_patch() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let (status, body) = post(
        state.clone(),
        "/users",
        r#"{"email":"round6-invite@example.com","password":"invitepw123","first_name":"R6"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create user: {body}");
    let user_id: String = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // The invited user can log in with the password the admin typed.
    let (status, body) = post_login(
        state.clone(),
        r#"{"email":"round6-invite@example.com","password":"invitepw123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login with invite password: {body}");

    // Duplicate-email create is a 409, not a 500.
    let (status, _) = post(
        state.clone(),
        "/users",
        r#"{"email":"round6-invite@example.com","password":"whatever123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate email must 409: {body}");

    // Admin password reset via PATCH takes effect: new password logs in,
    // old one is rejected.
    let (status, body) =
        patch(state.clone(), &format!("/users/{user_id}"), r#"{"password":"resetpw456"}"#).await;
    assert_eq!(status, StatusCode::OK, "patch password: {body}");

    let (status, body) = post_login(
        state.clone(),
        r#"{"email":"round6-invite@example.com","password":"resetpw456"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login with reset password: {body}");

    let (status, _) = post_login(
        state.clone(),
        r#"{"email":"round6-invite@example.com","password":"invitepw123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "old password must be rejected");

    let (status, _) = delete(state.clone(), &format!("/users/{user_id}")).await;
    assert_eq!(status, StatusCode::OK, "cleanup delete");
}

/// Fresh-eyes round 6 (major): create/update must reject invalid cron
/// expressions with 400 instead of persisting a schedule that silently
/// never fires. J-49 spellings (5/6/7-field) are accepted.
#[tokio::test]
async fn test_schedule_cron_validation_rejects_bad_expressions() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    for bad in ["not a cron", "* * *", "   "] {
        let (status, body) = post(
            state.clone(),
            "/schedules",
            &format!(
                r#"{{"name":"fx6-bad-{bad}","cron_expression":"{bad}","schedule_type":"server","service_id":""}}"#
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "cron {bad:?} must 400: {body}");
    }

    // PATCH-side validation: create a valid schedule, then try to break it.
    let (status, body) = post(
        state.clone(),
        "/schedules",
        r#"{"name":"fx6-valid","cron_expression":"0 2 * * *","schedule_type":"server","service_id":""}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "5-field crontab must be accepted: {body}");
    let schedule_id: String = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = patch(
        state.clone(),
        &format!("/schedules/{schedule_id}"),
        r#"{"cron_expression":"still not a cron"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "PATCH bad cron must 400: {body}");

    let (status, _) = delete(state.clone(), &format!("/schedules/{schedule_id}")).await;
    assert_eq!(status, StatusCode::OK, "cleanup delete");
}

/// P05.S22 (SRC-014): the GitHub source keeps the trigger type it is
/// given, and a value that names no trigger answers 400 naming the
/// field and changes nothing.
#[tokio::test]
async fn application_trigger_type_is_kept_and_validated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Trigger Project").await;
    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"trigger-app","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/save-github-provider"),
        r#"{"repository":"api","owner":"acme","branch":"main","trigger_type":"tag"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "tag trigger: {body}");
    let row = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app_id)
        .await
        .unwrap()
        .expect("application row");
    assert_eq!(row.trigger_type, Some(oxploy_infra::db::entities::enums::TriggerType::Tag));

    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/save-github-provider"),
        r#"{"repository":"other","owner":"acme","branch":"main","trigger_type":"pus"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "pus trigger: {body}");
    assert!(body.contains("trigger_type"), "the 400 names the field: {body}");
    let row = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app_id)
        .await
        .unwrap()
        .expect("application row");
    assert_eq!(row.trigger_type, Some(oxploy_infra::db::entities::enums::TriggerType::Tag));
    assert_eq!(row.repository.as_deref(), Some("api"), "the refused request changed nothing");
}

/// P05.S25 (PRV-021): a preview made by hand writes the pull request
/// address built from the repository the application names, keeps it on
/// a second deploy of the same preview, and takes `pull_request_url`
/// from the request where the application names no repository.
#[tokio::test]
async fn preview_pull_request_url_is_built_kept_and_validated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Preview Url Project").await;

    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"preview-url-app","project_id":"{project_id}"}}"#),
    )
    .await;
    let app_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = patch(
        state.clone(),
        &format!("/applications/{app_id}"),
        r#"{"is_preview_deployments_active":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "enable previews: {body}");
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/save-git-provider"),
        r#"{"custom_git_url":"https://git.example.com/acme/api.git","custom_git_branch":"main","custom_git_build_path":"/"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set git source: {body}");

    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/preview-deploy"),
        r#"{"branch":"feature","commit_sha":"0123abcd","pull_request_number":7}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "manual preview: {body}");
    let preview_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["preview_id"]
        .as_str()
        .expect("preview_id in the answer")
        .to_string();
    let row =
        oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &preview_id)
            .await
            .unwrap()
            .expect("preview row");
    assert_eq!(row.pull_request_url, "https://git.example.com/acme/api/pull/7");

    // The application moves to another repository; the preview it already
    // keeps for pull request 7 keeps the address its row has.
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/save-git-provider"),
        r#"{"custom_git_url":"https://git.example.com/other/repo.git","custom_git_branch":"main","custom_git_build_path":"/"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "move the git source: {body}");
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{app_id}/preview-deploy"),
        r#"{"branch":"feature-again","commit_sha":"0123abcd","pull_request_number":7}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "second manual preview: {body}");
    let row =
        oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &preview_id)
            .await
            .unwrap()
            .expect("preview row");
    assert_eq!(row.pull_request_url, "https://git.example.com/acme/api/pull/7");

    // An application that names no repository takes the address from the
    // request, over http or https alone.
    let (_, body) = post(
        state.clone(),
        "/applications",
        &format!(r#"{{"name":"preview-url-other","project_id":"{project_id}","source_type":"docker","docker_image":"busybox:1.37"}}"#),
    )
    .await;
    let other_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = patch(
        state.clone(),
        &format!("/applications/{other_id}"),
        r#"{"is_preview_deployments_active":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "enable previews on the other: {body}");
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{other_id}/preview-deploy"),
        r#"{"branch":"feature","commit_sha":"0123abcd","pull_request_number":9,"pull_request_url":"ftp://example.com/pull/9"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a non-web address: {body}");
    assert!(body.contains("pull_request_url"), "the 422 names the field: {body}");
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{other_id}/preview-deploy"),
        r#"{"branch":"feature","commit_sha":"0123abcd","pull_request_number":9,"pull_request_url":"https://example.com/pull/9"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "manual preview with an address: {body}");
    let preview_id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["preview_id"]
        .as_str()
        .expect("preview_id in the answer")
        .to_string();
    let row =
        oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &preview_id)
            .await
            .unwrap()
            .expect("preview row");
    assert_eq!(row.pull_request_url, "https://example.com/pull/9");
}

/// POST /ci/images with a bearer CI token instead of a session.
async fn post_with_bearer(
    state: AppState,
    uri: &str,
    json: &str,
    bearer: &str,
) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {bearer}"))
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// P05.S15 (BLD-026): a CI token registers an image against its own
/// application only (the route takes no application id), and revoking
/// the token ends it at once.
#[tokio::test]
async fn ci_token_registers_an_image_for_its_own_application_only() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project_id = create_project_via_api(state.clone(), "Ci Token Project").await;
    let mut app_ids = Vec::new();
    for name in ["ci-app-a", "ci-app-b"] {
        let (_, body) = post(
            state.clone(),
            "/applications",
            &format!(r#"{{"name":"{name}","project_id":"{project_id}"}}"#),
        )
        .await;
        app_ids.push(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let (status, body) = post(
        state.clone(),
        &format!("/applications/{}/ci-tokens", app_ids[0]),
        r#"{"name":"pipeline"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "make token: {body}");
    let made: serde_json::Value = serde_json::from_str(&body).unwrap();
    let token = made["token"].as_str().expect("the token, once").to_string();
    let token_id = made["id"].as_str().expect("token id").to_string();

    let (status, body) =
        post_with_bearer(state.clone(), "/ci/images", r#"{"image":"busybox:1.37"}"#, &token).await;
    assert_eq!(status, StatusCode::OK, "register image: {body}");
    let registered: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(registered["applicationId"], app_ids[0], "the token's own application: {body}");
    let row_a = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app_ids[0])
        .await
        .unwrap()
        .expect("row a");
    assert_eq!(row_a.docker_image.as_deref(), Some("busybox:1.37"));
    let row_b = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app_ids[1])
        .await
        .unwrap()
        .expect("row b");
    assert_ne!(
        row_b.docker_image.as_deref(),
        Some("busybox:1.37"),
        "the other application is untouched"
    );

    let (status, body) =
        delete(state.clone(), &format!("/applications/{}/ci-tokens/{token_id}", app_ids[0])).await;
    assert_eq!(status, StatusCode::OK, "revoke: {body}");
    let (status, _) =
        post_with_bearer(state.clone(), "/ci/images", r#"{"image":"busybox:1.37"}"#, &token).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a revoked token authenticates nothing");
}
