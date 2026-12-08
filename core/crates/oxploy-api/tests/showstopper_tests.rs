#![allow(clippy::unwrap_used)]
//! Regression tests for the bugs that stopped a clean install (P00.S09).
//!
//! `just e2e smoke`, the smoke scenario of the E2E runner, proves these on
//! real infrastructure. These tests keep each one fixed without needing
//! Docker.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::db::create_test_db_infra;
use oxploy_test_support::skip_without_database;
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-showstopper-tests";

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
        force_password_reset: Set(false),
    };
    user.insert(db).await.unwrap();
    let session = oxploy_infra::db::entities::session::ActiveModel {
        id: Set("test-session-id".to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(hash_session_token(AUTH_TOKEN)),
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
    session.insert(db).await.unwrap();
}

async fn state_core() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

async fn state_infra() -> AppState {
    use sea_orm::ConnectionTrait;
    let db = create_test_db_infra().await;
    setup_auth(&db).await;
    // Channel tables (like "custom") come from the real migrations now; only
    // the default organization row is seeded by hand.
    db.execute_unprepared(
        r#"INSERT INTO "organization" ("id", "name", "created_at", "owner_id")
           VALUES ('default', 'Default', '2026-01-01 00:00:00', 'test-admin-user-id')"#,
    )
    .await
    .unwrap();
    AppState::new_test(db)
}

/// Send a request through the API router, with auth. Returns status and body.
async fn call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let app = routers::build_api_v1(state).with_state(state.clone());
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"));
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn new_project(state: &AppState) -> String {
    let (status, org) = call(
        state,
        "POST",
        "/organizations",
        Some(json!({"name": "org", "owner_id": "test-admin-user-id"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org = org["id"].as_str().unwrap();
    let (status, body) =
        call(state, "POST", "/projects", Some(json!({"name": "proj", "organization_id": org})))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

async fn new_app(state: &AppState, project: &str) -> String {
    let (status, body) = call(
        state,
        "POST",
        "/applications",
        Some(json!({"name": "my-app", "project_id": project})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

/// Unknown API routes used to answer `200 text/html`, so typos looked like success.
#[tokio::test]
async fn unknown_api_routes_are_404_problem_json() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let app = oxploy_api::app(state);
    for uri in ["/api/v1/does-not-exist", "/api/nope", "/api"] {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let resp = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{uri}");
        let content_type = resp.headers()["content-type"].to_str().unwrap().to_owned();
        assert!(content_type.contains("problem+json"), "{uri}: {content_type}");
    }
}

/// The SPA fallback must keep working for the browser routes it exists for.
#[tokio::test]
async fn browser_routes_still_reach_the_spa_fallback() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let app = oxploy_api::app(state);
    for uri in ["/dashboard/projects", "/apiary", "/settings"] {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let resp = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
        let is_problem = resp
            .headers()
            .get("content-type")
            .is_some_and(|c| c.to_str().unwrap_or_default().contains("problem+json"));
        assert!(!is_problem, "{uri} must not get the API's 404");
    }
}

/// The admin sends an object. It must be stored as lines and read back the same.
#[tokio::test]
async fn saved_env_is_stored_as_lines_and_can_be_read_back() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;

    let (status, body) = call(
        &state,
        "POST",
        &format!("/applications/{app}/save-environment"),
        Some(json!({"env_vars": {"FOO": "bar", "N": 1}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) =
        call(&state, "GET", &format!("/applications/{app}/environment"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["env"], "FOO=bar\nN=1");

    // A .env string is equally valid, and is not stored with quotes.
    let (status, _) = call(
        &state,
        "POST",
        &format!("/applications/{app}/save-environment"),
        Some(json!({"env_vars": "A=1\nB=2"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = call(&state, "GET", &format!("/applications/{app}/environment"), None).await;
    assert_eq!(body["env"], "A=1\nB=2");
}

#[tokio::test]
async fn bad_env_input_is_rejected_and_stores_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;
    let (status, _) = call(
        &state,
        "POST",
        &format!("/applications/{app}/save-environment"),
        Some(json!({"env_vars": {"BAD NAME": "x"}})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, body) = call(&state, "GET", &format!("/applications/{app}/environment"), None).await;
    assert_eq!(body["env"], "");
}

/// `environment_id` was accepted and ignored: every app went to the default.
#[tokio::test]
async fn create_application_honors_environment_id() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let (status, env) = call(
        &state,
        "POST",
        &format!("/projects/{project}/environments"),
        Some(json!({"name": "staging"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{env}");
    let staging = env["id"].as_str().or_else(|| env["environment_id"].as_str()).unwrap();

    let (status, body) = call(
        &state,
        "POST",
        "/applications",
        Some(json!({"name": "in-staging", "project_id": project, "environment_id": staging})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["environment_id"], staging);

    // An environment from elsewhere must fail, and not land in the default one.
    let (status, _) = call(
        &state,
        "POST",
        "/applications",
        Some(json!({"name": "foreign", "project_id": project, "environment_id": "no-such-env"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A typo used to return `200` and quietly change nothing.
#[tokio::test]
async fn unknown_fields_are_rejected() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;

    let (status, _) = call(
        &state,
        "POST",
        "/applications",
        Some(json!({"name": "typo", "project_id": project, "docker_imagee": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _) =
        call(&state, "PATCH", &format!("/applications/{app}"), Some(json!({"descriptionn": "x"})))
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A new channel that silently receives nothing is a trap, so events start on.
#[tokio::test]
async fn new_channels_receive_every_event_unless_told_otherwise() {
    if skip_without_database().await {
        return;
    }
    let state = state_infra().await;
    let (status, created) = call(
        &state,
        "POST",
        "/notifications/custom",
        Some(json!({"name": "sink", "endpoint": "http://127.0.0.1:9/hook"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["notification_id"].as_str().unwrap();
    let (_, row) = call(&state, "GET", &format!("/notifications/{id}"), None).await;
    for flag in ["app_deploy", "app_build_error", "database_backup", "volume_backup"] {
        assert_eq!(row[flag], true, "{flag}: {row}");
    }

    let (status, created) = call(
        &state,
        "POST",
        "/notifications/custom",
        Some(json!({
            "name": "deploys-only",
            "endpoint": "http://127.0.0.1:9/hook",
            "events": {"database_backup": false},
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["notification_id"].as_str().unwrap();
    let (_, row) = call(&state, "GET", &format!("/notifications/{id}"), None).await;
    assert_eq!(row["database_backup"], false, "{row}");
    assert_eq!(row["app_deploy"], true, "{row}");
}

/// The generic test said "not implemented" with `200`, and a failed send was `200`.
#[tokio::test]
async fn a_failed_notification_test_returns_a_failure_status() {
    if skip_without_database().await {
        return;
    }
    let state = state_infra().await;
    // Nothing listens on port 9, so this send must fail.
    let (_, created) = call(
        &state,
        "POST",
        "/notifications/custom",
        Some(json!({"name": "dead", "endpoint": "http://127.0.0.1:9/hook"})),
    )
    .await;
    let id = created["notification_id"].as_str().unwrap();

    let (status, body) =
        call(&state, "POST", &format!("/notifications/{id}/test"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(!body.to_string().contains("not implemented"), "{body}");

    // The sweep keeps going and reports the failure per channel.
    let (status, body) = call(&state, "POST", "/notifications/test-all", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sent"], 0, "{body}");
    assert_eq!(body["failed"], 1, "{body}");
}
