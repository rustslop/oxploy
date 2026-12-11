#![allow(clippy::expect_used, clippy::unwrap_used)]
//! P04 verification: application command, health check and container
//! option validation at the API (P04.S02, P04.S03, P04.S06).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-runtime-tests";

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

/// P04.S02: unbalanced quotes in command/args are 422 on the application
/// and on a managed database; a quoted command is saved as written.
#[tokio::test]
async fn patch_rejects_unbalanced_command_and_args_on_app_and_database() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;

    for bad in [
        json!({ "command": "sh -c \"echo oops" }),
        json!({ "args": "-c \"echo oops" }),
        json!({ "command": "echo \\" }),
        json!({ "args": ["-c", 7] }),
    ] {
        let (status, body) =
            call(&state, "PATCH", &format!("/applications/{app}"), Some(bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "PATCH {bad}: {body}");
    }
    let (status, body) = call(
        &state,
        "PATCH",
        &format!("/applications/{app}"),
        Some(json!({ "command": "sh", "args": "-c \"echo hi && sleep 100\"" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "good command: {body}");
    assert_eq!(body["args"], json!(["-c", "echo hi && sleep 100"]));

    let envs = oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project)
        .await
        .unwrap();
    let environment_id = envs.first().expect("default environment").environment_id.clone();
    let (status, body) = call(
        &state,
        "POST",
        "/postgres",
        Some(json!({
            "name": "pg", "app_name": "pg", "database_password": "pw",
            "environment_id": environment_id, "database_name": "appdb", "database_user": "appuser"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create postgres: {body}");
    let pg = body["id"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &state,
        "POST",
        &format!("/postgres/{pg}/update"),
        Some(json!({ "command": "sh -c \"echo oops" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "bad db command: {body}");
    let (status, body) = call(
        &state,
        "POST",
        &format!("/postgres/{pg}/update"),
        Some(json!({ "command": "postgres", "args": ["-c", "max_connections=50"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "good db command: {body}");
}

/// P04.S03: a structured health check is validated at save time (422 on a
/// bad method, path, code, or a cmd check with no command) and saved.
#[tokio::test]
async fn patch_validates_the_structured_health_check() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;
    let good = json!({
        "health_check_enabled": true, "health_check_type": "http",
        "health_check_method": "GET", "health_check_scheme": "http",
        "health_check_host": "localhost", "health_check_port": 8080,
        "health_check_path": "/healthz", "health_check_return_code": 200,
        "health_check_interval": 7, "health_check_timeout": 3,
        "health_check_retries": 4, "health_check_start_period": 9
    });
    let (status, body) = call(&state, "PATCH", &format!("/applications/{app}"), Some(good)).await;
    assert_eq!(status, StatusCode::OK, "good health check: {body}");
    assert_eq!(body["health_check_enabled"], true);
    assert_eq!(body["health_check_path"], "/healthz");
    assert_eq!(body["health_check_port"], 8080);

    for bad in [
        json!({ "health_check_enabled": true, "health_check_type": "cmd" }),
        json!({ "health_check_enabled": true, "health_check_method": "FETCH" }),
        json!({ "health_check_enabled": true, "health_check_path": "healthz" }),
        json!({ "health_check_enabled": true, "health_check_return_code": 99 }),
        json!({ "health_check_enabled": true, "health_check_port": 70000 }),
        json!({ "health_check_enabled": true, "health_check_interval": 0 }),
    ] {
        let (status, body) =
            call(&state, "PATCH", &format!("/applications/{app}"), Some(bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "PATCH {bad}: {body}");
    }
}

/// P04.S06: privileged run options need the admin setting, and options
/// the local (Swarm) runtime cannot carry are 422 with a Swarm reason.
/// Labels save and come back.
#[tokio::test]
async fn patch_gates_privileged_and_swarm_incompatible_container_options() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;

    let (status, body) = call(
        &state,
        "PATCH",
        &format!("/applications/{app}"),
        Some(json!({ "custom_docker_run_options": "--privileged" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "privileged gated: {body}");

    let (status, body) = call(
        &state,
        "PATCH",
        "/settings",
        Some(json!({ "allow_privileged_container_options": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "turn the setting on: {body}");

    // Still 422 on the Swarm runtime, now saying Swarm cannot carry it.
    let (status, body) = call(
        &state,
        "PATCH",
        &format!("/applications/{app}"),
        Some(json!({ "custom_docker_run_options": "--privileged" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "privileged on swarm: {body}");
    assert!(body.to_string().contains("Swarm"), "the reason names Swarm: {body}");

    for bad in [
        json!({ "limits_cpuset": "0-1" }),
        json!({ "limits_memory_swap": "512m" }),
        json!({ "limits_memory_swappiness": 60 }),
        json!({ "limits_cpu_shares": 512 }),
        json!({ "container_runtime": "sysbox-runc" }),
        json!({ "is_consistent_container_name_enabled": true }),
        json!({ "custom_container_name": "my-container" }),
        json!({ "custom_docker_run_options": "--publish 80:80" }),
        json!({ "custom_labels": { "com.oxploy.managed": "false" } }),
    ] {
        let (status, body) =
            call(&state, "PATCH", &format!("/applications/{app}"), Some(bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "PATCH {bad}: {body}");
    }

    let (status, body) = call(
        &state,
        "PATCH",
        &format!("/applications/{app}"),
        Some(json!({
            "custom_labels": { "team": "platform" },
            "custom_network_aliases": ["alias-one"],
            "custom_docker_run_options": "--read-only --pids-limit 128"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "portable options: {body}");
    assert_eq!(body["custom_labels"]["team"], "platform");
}
