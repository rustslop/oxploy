#![allow(clippy::unwrap_used, clippy::expect_used)]
//! WebSocket authentication enforcement tests.
//!
//! Verifies that all six WebSocket endpoints reject connections without
//! credentials or with bad ones, with HTTP 401, and complete the upgrade
//! (`101 Switching Protocols`) for a valid session cookie or a
//! `Sec-WebSocket-Protocol: bearer.{api_key}` header.
//!
//! Salvaged from the `implementation` branch in P00.S07 and adapted to
//! `master`: the `user` entity gained `onboarding_completed_at`, and the
//! API-key `prefix` column holds the first 8 chars of the key body (not the
//! full `oxploy_…` string).
//!
//! Every handshake is a real one. The WS router is served by `axum::serve`
//! on a `TcpListener` and the client is a raw `TcpStream` that reads the
//! status line. The first version sent the upgrade through
//! `tower::ServiceExt::oneshot`, which cannot upgrade on axum 0.8, and read
//! any of 101, 426 or a 5xx as "the gate was passed"; a handler that
//! answered 500 to a valid user passed as accepted.

use std::str::FromStr as _;
use std::time::Duration;

use axum::http::StatusCode;
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long the router may take to answer one handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Build the WS router on its own, without the layers `app` puts around it.
fn ws_router(state: AppState) -> axum::Router {
    routers::build_ws_router(state.clone()).with_state(state)
}

/// What a handshake presents as credentials.
enum Credential {
    /// No cookie and no subprotocol header.
    Absent,
    /// `Cookie: __Host-oxploy_session=<token>`.
    SessionCookie(String),
    /// `Sec-WebSocket-Protocol: bearer.<api_key>`.
    BearerApiKey(String),
}

/// The status code of a raw HTTP/1.1 response, or its first line when that
/// is not a status line.
fn status_code(response: &[u8]) -> Result<StatusCode, String> {
    let first_line = response.split(|byte| *byte == b'\r').next().unwrap_or_default();
    let first_line = String::from_utf8_lossy(first_line);
    StatusCode::from_str(first_line.split(' ').nth(1).unwrap_or_default())
        .map_err(|error| format!("{first_line:?} is not an HTTP status line: {error}"))
}

/// Serve the WS router on a real socket, send it one WebSocket upgrade
/// request for `uri`, and return the status code of the handshake response.
async fn handshake(state: AppState, uri: &str, credential: Credential) -> StatusCode {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server =
        tokio::spawn(async move { axum::serve(listener, ws_router(state)).await.unwrap() });

    let credential_header = match credential {
        Credential::Absent => String::new(),
        Credential::SessionCookie(token) => format!("Cookie: __Host-oxploy_session={token}\r\n"),
        Credential::BearerApiKey(api_key) => {
            format!("Sec-WebSocket-Protocol: bearer.{api_key}\r\n")
        }
    };
    let request = format!(
        "GET {uri} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
         {credential_header}\r\n"
    );

    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let mut chunk = [0u8; 1024];
    let head = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        while !response.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).await.unwrap();
            if read == 0 {
                break;
            }
            response.extend_from_slice(&chunk[..read]);
        }
    })
    .await;
    server.abort();
    head.expect("the WS router did not finish a handshake response in time");
    status_code(&response).expect("the WS router did not answer with HTTP")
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
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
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
        scopes: Set(Some(serde_json::json!(["root"]))),
        legacy_root_warning: Set(false),
        limit_projects: Set(None),
        limit_services: Set(None),
        expiration_warning_sent_at: Set(None),
    };
    api_key.insert(db).await.unwrap();

    raw_key.to_string()
}

/// Send a WebSocket upgrade request with no credentials.
async fn ws_upgrade_no_auth(state: AppState, uri: &str) -> StatusCode {
    handshake(state, uri, Credential::Absent).await
}

/// Send a WebSocket upgrade request with a session cookie.
async fn ws_upgrade_with_cookie(state: AppState, uri: &str, token: &str) -> StatusCode {
    handshake(state, uri, Credential::SessionCookie(token.to_owned())).await
}

/// Send a WebSocket upgrade request with an API key in
/// Sec-WebSocket-Protocol.
async fn ws_upgrade_with_bearer(state: AppState, uri: &str, api_key: &str) -> StatusCode {
    handshake(state, uri, Credential::BearerApiKey(api_key.to_owned())).await
}

// =========================================================================
// Tests: unauthenticated connections are rejected with 401
// =========================================================================

#[tokio::test]
async fn ws_terminal_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/terminal?server_id=local").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_logs_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/docker-container-logs/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_terminal_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/docker-container-terminal/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_deployment_logs_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/listen-deployment/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_container_stats_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/listen-docker-stats-monitoring/abc123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_drawer_logs_rejects_unauthenticated() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_no_auth(state, "/ws/drawer-logs?path=test.log").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// =========================================================================
// Tests: session cookie authentication passes auth gate
// =========================================================================

#[tokio::test]
async fn ws_terminal_accepts_session_cookie() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status = ws_upgrade_with_cookie(state, "/ws/terminal?server_id=local", &token).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_deployment_logs_accepts_session_cookie() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status =
        ws_upgrade_with_cookie(state, "/ws/listen-deployment/test-deploy-id", &token).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_drawer_logs_accepts_session_cookie() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let token = insert_session(&state.db).await;
    let status = ws_upgrade_with_cookie(state, "/ws/drawer-logs?path=test.log", &token).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

// =========================================================================
// Tests: API key via Sec-WebSocket-Protocol passes auth gate
// =========================================================================

#[tokio::test]
async fn ws_terminal_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/terminal?server_id=local", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_container_logs_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/docker-container-logs/abc123", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_container_terminal_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/docker-container-terminal/abc123", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_deployment_logs_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/listen-deployment/test-deploy-id", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_container_stats_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/listen-docker-stats-monitoring/abc123", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn ws_drawer_logs_accepts_api_key_bearer() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let api_key = insert_api_key(&state.db).await;
    let status = ws_upgrade_with_bearer(state, "/ws/drawer-logs?path=test.log", &api_key).await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
}

// =========================================================================
// Tests: invalid credentials are rejected
// =========================================================================

#[tokio::test]
async fn ws_terminal_rejects_invalid_cookie() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_with_cookie(state, "/ws/terminal?server_id=local", "bad-token").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_terminal_rejects_invalid_bearer_key() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status =
        ws_upgrade_with_bearer(state, "/ws/terminal?server_id=local", "oxploy_invalidkey0000")
            .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ws_drawer_logs_rejects_invalid_cookie() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let status = ws_upgrade_with_cookie(state, "/ws/drawer-logs?path=test.log", "bad-token").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
