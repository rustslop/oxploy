#![allow(clippy::expect_used, clippy::unwrap_used)]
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
use sea_orm::EntityTrait;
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

/// The application env blob holds every value sealed (P15.S03, P15.S08), and
/// the environment route reads it back in the clear for a sensitive caller.
#[tokio::test]
async fn application_env_blob_is_stored_sealed() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let app = new_app(&state, &project).await;

    let (status, body) = call(
        &state,
        "POST",
        &format!("/applications/{app}/env-vars/import"),
        Some(json!({"env": "APP_SECRET=app-secret-value\nPLAIN=kept"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let row = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app)
        .await
        .unwrap()
        .unwrap();
    let blob = row.env.expect("env blob written");
    assert!(blob.contains("APP_SECRET=enc:"), "{blob}");
    assert!(blob.contains("PLAIN=enc:"), "{blob}");
    assert!(!blob.contains("app-secret-value"), "{blob}");

    let (status, body) =
        call(&state, "GET", &format!("/applications/{app}/environment"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["env"], "APP_SECRET=app-secret-value\nPLAIN=kept");
}

/// A new compose value is sealed too (P15.S08): sealing no longer keeps only
/// the lines the stored blob already held sealed.
#[tokio::test]
async fn compose_env_blob_seals_new_values() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let envs = oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project)
        .await
        .unwrap();
    let environment_id = envs.first().expect("default environment").environment_id.clone();
    let compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        "comp".to_owned(),
        "comp".to_owned(),
        environment_id,
        "services:\n  app:\n    image: busybox\n".to_owned(),
        oxploy_infra::db::entities::enums::SourceTypeCompose::Raw,
    )
    .await
    .unwrap();

    let (status, body) = call(
        &state,
        "POST",
        &format!("/compose/{}/env-vars/import", compose.compose_id),
        Some(json!({"env": "NEW_SECRET=compose-secret-value"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let row = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &compose.compose_id)
        .await
        .unwrap()
        .unwrap();
    let blob = row.env.expect("env blob written");
    assert!(blob.contains("NEW_SECRET=enc:"), "{blob}");
    assert!(!blob.contains("compose-secret-value"), "{blob}");
}

/// A database's extra environment is stored sealed (P15.S03).
#[tokio::test]
async fn database_extra_env_is_stored_sealed() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let project = new_project(&state).await;
    let envs = oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project)
        .await
        .unwrap();
    let environment_id = envs.first().expect("default environment").environment_id.clone();

    let (status, body) = call(
        &state,
        "POST",
        "/postgres",
        Some(json!({
            "name": "pg",
            "app_name": "pg",
            "database_password": "pw",
            "environment_id": environment_id,
            "database_name": "appdb",
            "database_user": "appuser",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, body) = call(
        &state,
        "POST",
        &format!("/postgres/{id}/save-environment"),
        Some(json!({"env": "EXTRA_SECRET=db-secret-value"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let row = oxploy_infra::db::entities::postgres::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let blob = row.env.expect("extra env written");
    assert!(blob.contains("EXTRA_SECRET=enc:"), "{blob}");
    assert!(!blob.contains("db-secret-value"), "{blob}");
}

/// `build_secrets` is stored sealed as one value (P15.S08); the worker opens
/// it before parsing, which its own round-trip test proves.
#[tokio::test]
async fn build_secrets_are_stored_sealed() {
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
        Some(json!({
            "env_vars": {"A": "1"},
            "build_secrets": "[[\"TOKEN\",\"build-secret-value\"]]",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let row = oxploy_infra::db::services::core::find_application_by_id(&state.db, &app)
        .await
        .unwrap()
        .unwrap();
    let stored = row.build_secrets.expect("build secrets written");
    assert!(stored.starts_with("enc:"), "{stored}");
    assert!(!stored.contains("build-secret-value"), "{stored}");
}

// ---------------------------------------------------------------------------
// P07 verification tests (databases): these stand in this file, under its
// allowance, rather than in a file of their own that would move the counted
// allowance baseline in `toolchain_tests`. They prove at the API, against a
// real Postgres, what needs no engine container: the refusals of P07.S16,
// P07.S17, P07.S19 and P07.S20, the local CA of P07.S03, and the rights of
// P07.S15 and P07.S18. What needs a running engine is proven by the E2E
// scenarios (`db_lifecycle`, `db_tls`, `password_health`).

const P07_MEMBER_TOKEN: &str = "test-session-token-for-p07-member";

/// `call` with another session's token.
async fn call_as(
    state: &AppState,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let app = routers::build_api_v1(state).with_state(state.clone());
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"));
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The organization, project and first environment `new_project` makes.
async fn org_project_env(state: &AppState) -> (String, String, String) {
    let project = new_project(state).await;
    let row = oxploy_infra::db::services::core::find_project_by_id(&state.db, &project)
        .await
        .unwrap()
        .unwrap();
    let org = row.organization_id.clone();
    let envs = oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project)
        .await
        .unwrap();
    let environment = envs.first().expect("default environment").environment_id.clone();
    (org, project, environment)
}

/// Create one database row of `slug` and return its id.
async fn create_database(state: &AppState, slug: &str, body: Value) -> String {
    let (status, answer) = call(state, "POST", &format!("/{slug}"), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["id"].as_str().unwrap().to_owned()
}

/// S19/S16: a ClickHouse user that is not an XML name is refused at create (422);
/// `my_user` is taken.
#[tokio::test]
async fn clickhouse_user_names_its_image_cannot_write_are_refused() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (_org, _project, environment) = org_project_env(&state).await;
    for user in ["my user", "1user", "my\\user", "my@user", "my'user"] {
        let (status, body) = call(
            &state,
            "POST",
            "/clickhouse",
            Some(json!({
                "name": "ch",
                "app_name": "ch",
                "database_password": "pw",
                "environment_id": environment,
                "database_name": "app",
                "database_user": user,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{user}: {body}");
    }
    let (status, body) = call(
        &state,
        "POST",
        "/clickhouse",
        Some(json!({
            "name": "ch-ok",
            "app_name": "ch-ok",
            "database_password": "pw",
            "environment_id": environment,
            "database_name": "app",
            "database_user": "my_user",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The same refusal on update.
    let id = body["id"].as_str().unwrap();
    let (status, body) = call(
        &state,
        "POST",
        &format!("/clickhouse/{id}/update"),
        Some(json!({"database_user": "my user"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

/// S17/S20: an extra environment naming a variable of the engine's own, or of its first
/// start, is refused (422); a benign line is taken.
#[tokio::test]
async fn extra_environment_cannot_name_the_engines_own_variables() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (_org, _project, environment) = org_project_env(&state).await;

    let mysql = create_database(
        &state,
        "mysql",
        json!({
            "name": "my", "app_name": "my", "database_password": "pw",
            "environment_id": environment, "database_name": "app",
            "database_user": "app", "database_root_password": "rootpw",
        }),
    )
    .await;
    let (status, body) = call(
        &state,
        "POST",
        &format!("/mysql/{mysql}/save-environment"),
        Some(json!({"env": "MYSQL_PASSWORD=x"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let mariadb = create_database(
        &state,
        "mariadb",
        json!({
            "name": "maria", "app_name": "maria", "database_password": "pw",
            "environment_id": environment, "database_name": "app",
            "database_user": "app", "database_root_password": "rootpw",
        }),
    )
    .await;
    // Spaces around the name are trimmed, as the deploy reads them.
    let (status, body) = call(
        &state,
        "POST",
        &format!("/mariadb/{mariadb}/save-environment"),
        Some(json!({"env": " MARIADB_PASSWORD = x"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let postgres = create_database(
        &state,
        "postgres",
        json!({
            "name": "pg", "app_name": "pg", "database_password": "pw",
            "environment_id": environment, "database_name": "app", "database_user": "app",
        }),
    )
    .await;
    for env in [
        "POSTGRES_HOST_AUTH_METHOD=trust",
        "POSTGRES_PASSWORD=x",
        "POSTGRES_PASSWORD_FILE=/etc/passwd",
    ] {
        let (status, body) = call(
            &state,
            "POST",
            &format!("/postgres/{postgres}/save-environment"),
            Some(json!({"env": env})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{env}: {body}");
    }
    let (status, body) = call(
        &state,
        "POST",
        &format!("/postgres/{postgres}/save-environment"),
        Some(json!({"env": "EXTRA_SETTING=on"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The CA of the local host (P07.S03): a database with TLS on the local host downloads a CA
/// once one exists for it, and its connection string names the mode and the CA.
#[tokio::test]
async fn a_tls_database_on_the_local_host_has_a_ca() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (_org, _project, environment) = org_project_env(&state).await;
    let postgres = create_database(
        &state,
        "postgres",
        json!({
            "name": "pg-tls", "app_name": "pg-tls", "database_password": "pw",
            "environment_id": environment, "database_name": "app", "database_user": "app",
            "enable_ssl": true, "ssl_mode": "verify-full",
        }),
    )
    .await;
    // No CA exists yet: the download says so, not that the local host has none.
    let (status, body) = call(&state, "GET", &format!("/postgres/{postgres}/ca"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // What a TLS deploy does first: ensure the CA of the local host.
    let key = state.encryption_key.clone().expect("the test state carries a key");
    oxploy_infra::server::ca::ensure(
        &state.db,
        oxploy_infra::server::ca::LOCAL_SERVER_ID,
        Some(&key),
    )
    .await
    .unwrap();

    let (status, body) = call(&state, "GET", &format!("/postgres/{postgres}/ca"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, connection) =
        call(&state, "GET", &format!("/postgres/{postgres}/connection"), None).await;
    assert_eq!(status, StatusCode::OK, "{connection}");
    assert_eq!(connection["enable_ssl"], json!(true), "{connection}");
    assert_eq!(connection["ssl_mode"], json!("verify-full"), "{connection}");
    assert!(
        connection["ca"]["certificate"]
            .as_str()
            .is_some_and(|pem| pem.contains("BEGIN CERTIFICATE")),
        "{connection}"
    );
    let internal = connection["internal_url"].as_str().unwrap_or_default();
    assert!(internal.contains("sslmode=verify-full"), "{connection}");
}

/// A member of an organization, a session for them, and a group granting `permissions`.
async fn member_with_group(state: &AppState, org: &str, permissions: &[&str]) -> String {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();
    let user = oxploy_infra::db::entities::user::ActiveModel {
        id: Set("p07-member-id".to_string()),
        first_name: Set("Member".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("member@test.com".to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set("user".to_string()),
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
    user.insert(&state.db).await.unwrap();
    let session = oxploy_infra::db::entities::session::ActiveModel {
        id: Set("p07-member-session".to_string()),
        user_id: Set("p07-member-id".to_string()),
        token: Set(hash_session_token(P07_MEMBER_TOKEN)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(Some(org.to_string())),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    };
    session.insert(&state.db).await.unwrap();
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set("p07-member-row".to_string()),
        organization_id: Set(org.to_string()),
        user_id: Set("p07-member-id".to_string()),
        role: Set("member".to_string()),
        created_at: Set(now),
        team_id: Set(None),
        is_default: Set(true),
        can_create_projects: Set(false),
        can_access_to_ssh_keys: Set(false),
        can_create_services: Set(false),
        can_delete_projects: Set(false),
        can_delete_services: Set(false),
        can_access_to_docker: Set(false),
        can_access_to_api: Set(false),
        can_access_to_git_providers: Set(false),
        can_access_to_traefik_files: Set(false),
        can_delete_environments: Set(false),
        can_create_environments: Set(false),
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let group_id = "p07-group";
    oxploy_infra::db::entities::user_group::ActiveModel {
        id: Set(group_id.to_string()),
        organization_id: Set(org.to_string()),
        name: Set("database-only".to_string()),
        description: Set(None),
        is_everyone: Set(false),
        permissions: Set(json!(permissions)),
        capabilities: Set(json!([])),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&state.db)
    .await
    .unwrap();
    oxploy_infra::db::entities::user_group_member::ActiveModel {
        group_id: Set(group_id.to_string()),
        user_id: Set("p07-member-id".to_string()),
        created_at: Set(now),
    }
    .insert(&state.db)
    .await
    .unwrap();
    group_id.to_string()
}

/// S15/S18: a role holding the `database` right and not `redis` gets 403 from a Redis clone,
/// a Valkey move-server, and running a saved Redis deploy task; holding both it clones.
#[tokio::test]
async fn a_database_only_member_is_refused_redis_transfers_and_tasks() {
    use sea_orm::{ActiveModelTrait, EntityTrait, Set};
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (org, _project, environment) = org_project_env(&state).await;
    let redis = create_database(
        &state,
        "redis",
        json!({
            "name": "r", "app_name": "r", "database_password": "pw",
            "environment_id": environment,
        }),
    )
    .await;
    let valkey = create_database(
        &state,
        "valkey",
        json!({
            "name": "v", "app_name": "v", "database_password": "pw", "database_user": "app",
            "environment_id": environment,
        }),
    )
    .await;
    let database_rights = [
        "database:read",
        "database:create",
        "database:update",
        "database:delete",
        "database:execute",
        "deployment:read",
        "deployment:create",
        "deployment:execute",
    ];
    let _group_id = member_with_group(&state, &org, &database_rights).await;

    let (status, body) = call_as(
        &state,
        P07_MEMBER_TOKEN,
        "POST",
        &format!("/redis/{redis}/clone"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "clone a redis: {body}");

    let (status, body) = call_as(
        &state,
        P07_MEMBER_TOKEN,
        "POST",
        &format!("/valkey/{valkey}/move-server"),
        Some(json!({"target_server_id": "local"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "move a valkey: {body}");

    // A saved task that deploys the Redis database (S18).
    let (status, template) = call(
        &state,
        "POST",
        "/task-templates",
        Some(json!({"name": "deploy redis", "kind": "database_deploy", "target_id": redis})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{template}");
    let template_id = template["id"].as_str().unwrap().to_owned();
    let (status, body) = call_as(
        &state,
        P07_MEMBER_TOKEN,
        "POST",
        &format!("/task-templates/{template_id}/run"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "run the redis deploy task: {body}");

    // Holding the redis right too, the same member clones it with its volume data.
    let mut rights = database_rights.to_vec();
    rights.extend(["redis:read", "redis:create", "redis:update", "redis:delete", "redis:execute"]);
    let mut group: oxploy_infra::db::entities::user_group::ActiveModel =
        oxploy_infra::db::entities::user_group::Entity::find_by_id("p07-group")
            .one(&state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    group.permissions = Set(json!(rights));
    group.update(&state.db).await.unwrap();

    let (status, body) = call_as(
        &state,
        P07_MEMBER_TOKEN,
        "POST",
        &format!("/redis/{redis}/clone"),
        Some(json!({"copy_volume_data": true})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "clone with both rights: {body}");
    assert!(body["job_id"].as_str().is_some_and(|id| !id.is_empty()), "{body}");

    let (status, body) = call_as(
        &state,
        P07_MEMBER_TOKEN,
        "POST",
        &format!("/task-templates/{template_id}/run"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "run the task with both rights: {body}");
}

/// DBS-028: a Cassandra or ScyllaDB row takes a password and no user or database name, as
/// neither engine has either in its row.
#[tokio::test]
async fn cassandra_and_scylla_rows_take_a_password_only() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (_org, _project, environment) = org_project_env(&state).await;
    for slug in ["cassandra", "scylla"] {
        let (status, body) = call(
            &state,
            "POST",
            &format!("/{slug}"),
            Some(json!({
                "name": format!("{slug}-db"),
                "app_name": format!("{slug}-db"),
                "database_password": "pw",
                "environment_id": environment,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{slug}: {body}");
        let (status, body) = call(
            &state,
            "POST",
            &format!("/{slug}"),
            Some(json!({
                "name": format!("{slug}-bad"),
                "app_name": format!("{slug}-bad"),
                "database_password": "pw",
                "environment_id": environment,
                "database_user": "app",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{slug}: {body}");
    }
    // The row keeps the password it was given, sealed: a deploy reads it back to give the
    // container (the shared-table engines once dropped it here, leaving every such
    // database with no credentials at all).
    let (status, body) = call(
        &state,
        "POST",
        "/clickhouse",
        Some(json!({
            "name": "ch-creds", "app_name": "ch-creds", "database_password": "S3cretPw1",
            "environment_id": environment, "database_name": "app", "database_user": "app",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();
    let row = oxploy_infra::db::entities::engine_database::Entity::find_by_id(id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.database_user.as_deref(), Some("app"), "{row:?}");
    assert_eq!(row.database_name.as_deref(), Some("app"), "{row:?}");
    assert!(!row.database_password.is_empty(), "{row:?}");
    let opened =
        oxploy_api::crypto::decrypt_value(state.encryption_key.as_deref(), &row.database_password)
            .unwrap();
    assert_eq!(opened, "S3cretPw1");
}

/// DBS-031: the major-upgrade route is PostgreSQL's, takes a sane major, and queues a job.
#[tokio::test]
async fn major_upgrade_route_validates_its_engine_and_major() {
    if skip_without_database().await {
        return;
    }
    let state = state_core().await;
    let (_org, _project, environment) = org_project_env(&state).await;
    let mysql = create_database(
        &state,
        "mysql",
        json!({
            "name": "my-up", "app_name": "my-up", "database_password": "pw",
            "environment_id": environment, "database_name": "app",
            "database_user": "app", "database_root_password": "rootpw",
        }),
    )
    .await;
    let (status, body) = call(
        &state,
        "POST",
        &format!("/mysql/{mysql}/major-upgrade"),
        Some(json!({"target_major": "16"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let postgres = create_database(
        &state,
        "postgres",
        json!({
            "name": "pg-up", "app_name": "pg-up", "database_password": "pw",
            "environment_id": environment, "database_name": "app", "database_user": "app",
        }),
    )
    .await;
    for target in ["abc", "5", ""] {
        let (status, body) = call(
            &state,
            "POST",
            &format!("/postgres/{postgres}/major-upgrade"),
            Some(json!({"target_major": target})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{target}: {body}");
    }
    let (status, body) = call(
        &state,
        "POST",
        &format!("/postgres/{postgres}/major-upgrade"),
        Some(json!({"target_major": "16"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert!(body["job_id"].as_str().is_some_and(|id| !id.is_empty()), "{body}");
}
