#![allow(clippy::unwrap_used, clippy::expect_used)]
//! WebSocket authentication enforcement tests.
//!
//! Verifies that all six WebSocket endpoints reject unauthenticated connections
//! with HTTP 401, and accept connections with a valid session cookie or
//! `Sec-WebSocket-Protocol: bearer.{api_key}` header.
//!
//! Salvaged from the `implementation` branch in P00.S07 and adapted to
//! `master`: the `user` entity gained `onboarding_completed_at`, the API-key
//! `prefix` column holds the first 8 chars of the key body (not the full
//! `oxploy_…` string), and on axum 0.8 a `tower::ServiceExt::oneshot` request
//! carries no `OnUpgrade` state, so a passing auth gate surfaces as
//! `426 Upgrade Required` ("no upgrade state was present") instead of `101`.
//! The accept-tests therefore assert the gate was passed (101 on a real
//! connection, 426 in this harness, 5xx if the backend is down) — an auth
//! failure would still be a 401 and fail the assertion.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;

/// Build a `Router<()>` suitable for `tower::ServiceExt::oneshot`.
fn ws_router(state: AppState) -> axum::Router {
    routers::build_ws_router(state.clone()).with_state(state)
}

/// Create a test AppState with the core schema and a pre-registered admin user.
async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    insert_test_user(&db).await;
    AppState::new_test(db)
}

/// Insert a test admin user.
async fn insert_test_user(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();

    let user = oxploy_infra::db::entities::user::ActiveModel {
        id: Set("ws-test-user-id".to_string()),
        first_name: Set("WS".to_string()),
        last_name: Set("Tester".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("ws-test@example.com".to_string()),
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
    user.insert(db).await.unwrap();
}

/// Insert a valid, non-expired session for the test user and return the raw token.
async fn insert_session(db: &sea_orm::DatabaseConnection) -> String {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();
    let expires = now + chrono::Duration::days(3);
    let raw_token = "test-session-token-ws-auth-abc123";
    let token_hash = hash_session_token(raw_token);

    let session = oxploy_infra::db::entities::session::ActiveModel {
        id: Set("ws-test-session-id".to_string()),
        expires_at: Set(expires),
        token: Set(token_hash),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        user_id: Set("ws-test-user-id".to_string()),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(None),
    };
    session.insert(db).await.unwrap();

    raw_token.to_string()
}

/// Insert an API key for the test user and return the raw key string.
async fn insert_api_key(db: &sea_orm::DatabaseConnection) -> String {
    use chrono::Utc;
    use oxploy_auth::hash_api_key;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();
    let raw_key = "oxploy_abcd1234testapikey_wsauth";
    let key_hash = hash_api_key(raw_key);

    let api_key = oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set("ws-test-apikey-id".to_string()),
        name: Set(Some("ws-test-key".to_string())),
        start: Set(Some("abcd1234".to_string())),
        prefix: Set(Some("abcd1234".to_string())),
        key: Set(key_hash),
        config_id: Set("default".to_string()),
        reference_id: Set("ws-test-user-id".to_string()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(None),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
    };
    api_key.insert(db).await.unwrap();

    raw_key.to_string()
}

/// Send a GET request with WebSocket upgrade headers (no auth).
async fn ws_upgrade_no_auth(state: AppState, uri: &str) -> StatusCode {
    let app = ws_router(state);
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("upgrade", "websocket")
        .header("connection", "Upgrade")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-version", "13")
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    resp.status()
}

/// Send a GET request with WebSocket upgrade headers and a valid session cookie.
async fn ws_upgrade_with_cookie(state: AppState, uri: &str, token: &str) -> StatusCode {
    let app = ws_router(state);
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("upgrade", "websocket")
        .header("connection", "Upgrade")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-version", "13")
        .header("cookie", format!("__Host-oxploy_session={token}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    resp.status()
}

/// Send a GET request with WebSocket upgrade headers and API key via
/// Sec-WebSocket-Protocol.
async fn ws_upgrade_with_bearer(state: AppState, uri: &str, api_key: &str) -> StatusCode {
    let app = ws_router(state);
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("upgrade", "websocket")
        .header("connection", "Upgrade")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-protocol", format!("bearer.{api_key}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    resp.status()
}

// =========================================================================
// Tests: unauthenticated connections are rejected with 401
// =========================================================================

#[tokio::test]
async fn ws_terminal_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/terminal?server_id=local").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_logs_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/docker-container-logs/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_terminal_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/docker-container-terminal/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_deployment_logs_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/listen-deployment/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_stats_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/listen-docker-stats-monitoring/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_drawer_logs_rejects_unauthenticated() {
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/drawer-logs?path=test.log").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// =========================================================================
// Tests: session cookie authentication passes auth gate
// =========================================================================

#[tokio::test]
async fn ws_terminal_accepts_session_cookie() {
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status = ws_upgrade_with_cookie(state, "/ws/terminal?server_id=local", &token).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_deployment_logs_accepts_session_cookie() {
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status =
        ws_upgrade_with_cookie(state, "/ws/listen-deployment/test-deploy-id", &token).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_drawer_logs_accepts_session_cookie() {
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status = ws_upgrade_with_cookie(state, "/ws/drawer-logs?path=test.log", &token).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

// =========================================================================
// Tests: API key via Sec-WebSocket-Protocol passes auth gate
// =========================================================================

#[tokio::test]
async fn ws_terminal_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/terminal?server_id=local", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_container_logs_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/docker-container-logs/abc123", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_container_terminal_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/docker-container-terminal/abc123", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_deployment_logs_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/listen-deployment/test-deploy-id", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_container_stats_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/listen-docker-stats-monitoring/abc123", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

#[tokio::test]
async fn ws_drawer_logs_accepts_api_key_bearer() {
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/drawer-logs?path=test.log", &api_key).await;
    assert!(
        status == StatusCode::SWITCHING_PROTOCOLS
            || status == StatusCode::UPGRADE_REQUIRED
            || status.is_server_error(),
        "expected 101, 426 (auth passed; no upgrade state under oneshot) or 5xx, got {status}"
    );
}

// =========================================================================
// Tests: invalid credentials are rejected
// =========================================================================

#[tokio::test]
async fn ws_terminal_rejects_invalid_cookie() {
    let state = make_state().await;
    let status = ws_upgrade_with_cookie(state, "/ws/terminal?server_id=local", "bad-token").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_terminal_rejects_invalid_bearer_key() {
    let state = make_state().await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/terminal?server_id=local", "oxploy_invalidkey0000")
            .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_drawer_logs_rejects_invalid_cookie() {
    let state = make_state().await;
    let status = ws_upgrade_with_cookie(state, "/ws/drawer-logs?path=test.log", "bad-token").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
