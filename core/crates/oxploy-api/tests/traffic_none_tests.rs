#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Traffic analytics on a server that routes through none (OBS-038,
//! P12.S22): turning the analytics off there answers 200 without asking
//! the server for a `traefik.yml` it may never have had, and the rest of
//! the request (the IP mode, an emptied list of trusted proxies) is saved.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "test-session-token-for-traffic-none-tests";

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set("Admin".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(email.to_string()),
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
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_session(db: &sea_orm::DatabaseConnection, id: &str, user_id: &str, token: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(id.to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(oxploy_auth::hash_session_token(token)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(db)
    .await
    .unwrap();
}

/// A panel whose local host routes through `none`, with the traffic
/// analytics of that host on and one trusted proxy named: the state a
/// server that switched to `none` with its analytics on is in, having
/// never had a Traefik of its own.
async fn traffic_none_state() -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db, "traffic-none-admin", "admin@traffic-none.test").await;
    insert_session(&db, "traffic-none-session", "traffic-none-admin", ADMIN_TOKEN).await;
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_string()),
        proxy_type: Set("none".to_string()),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    oxploy_infra::db::entities::server_traffic::ActiveModel {
        server_id: Set("local".to_string()),
        enabled: Set(true),
        ip_mode: Set("hashed".to_string()),
        trusted_proxies: Set(json!(["10.0.0.1"])),
        log_offset: Set(0),
        access_log_added: Set(false),
        request_log_on: Set(false),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: "/tmp".into(), ..AppConfig::default() });
    state
}

fn app(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    builder = builder.header("cookie", format!("__Host-oxploy_session={ADMIN_TOKEN}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

/// Acceptance: on a server that routes through `none` and never had
/// Traefik, turning the analytics off answers 200 with `enabled` false,
/// and a `PUT` carrying an IP mode and an emptied list of trusted
/// proxies saves both there.
#[tokio::test]
async fn traffic_none_turns_off_without_a_traefik_config() {
    if skip_without_database().await {
        return;
    }
    let state = traffic_none_state().await;

    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": false, "ip_mode": "full", "trusted_proxies": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["ip_mode"], "full");
    assert_eq!(body["trusted_proxies"], json!([]));
    assert_eq!(body["proxy_type"], "none");
    assert!(body["proxy_restarted"].is_null(), "body: {body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("routes through none"), "message: {message}");

    // What was saved is what a GET answers, not what the PUT echoed.
    let (status, body) = send(&state, "GET", "/servers/local/traffic", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["ip_mode"], "full");
    assert_eq!(body["trusted_proxies"], json!([]));

    // Turning them on there stays refused, as naming a proxy to trust is.
    let (status, body) =
        send(&state, "PUT", "/servers/local/traffic", Some(json!({ "enabled": true }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": false, "trusted_proxies": ["10.0.0.9"] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
}
