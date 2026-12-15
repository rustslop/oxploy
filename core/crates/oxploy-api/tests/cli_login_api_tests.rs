#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Focused reproduction for the cli_everyday login timeout: start a
//! sign-in request, approve it as the admin, then poll with the device
//! code and expect the key handed over once.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "cli-login-admin-token";

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string()),
        first_name: Set("Cli".to_string()),
        last_name: Set("Admin".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("cli-admin@test".to_string()),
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
    .insert(&db)
    .await
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("cli-admin-session".to_string()),
        user_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string()),
        token: Set(oxploy_auth::hash_session_token(ADMIN_TOKEN)),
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
    .insert(&db)
    .await
    .unwrap();
    AppState::new_test(db)
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    cookie: bool,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if cookie {
        builder = builder.header("cookie", format!("__Host-oxploy_session={ADMIN_TOKEN}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, serde_json::from_str(&text).unwrap_or_else(|_| json!({"_raw": text})))
}

#[tokio::test]
async fn cli_login_start_approve_poll_hands_over_the_key_once() {
    if skip_without_database().await {
        return;
    }
    let _ = tracing_subscriber::fmt::try_init();
    let state = make_state().await;

    let (status, started) = send(&state, "POST", "/auth/cli/start", Some(json!({"device_name":"oxploy on linux","scopes":["read","write","deploy"],"expires_in_days":30})), false).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let device_code = started["device_code"].as_str().expect("device_code").to_owned();
    let user_code = started["user_code"].as_str().expect("user_code").to_owned();
    assert!(!device_code.is_empty() && !user_code.is_empty(), "{started}");

    let (status, pending) =
        send(&state, "POST", "/auth/cli/poll", Some(json!({"device_code":device_code})), false)
            .await;
    assert_eq!(status, StatusCode::OK, "{pending}");
    assert_eq!(pending["status"], json!("pending"), "{pending}");

    let (status, approved) =
        send(&state, "POST", "/auth/cli/approve", Some(json!({"user_code":user_code})), true).await;
    assert_eq!(status, StatusCode::OK, "{approved}");

    let (status, handed) =
        send(&state, "POST", "/auth/cli/poll", Some(json!({"device_code":device_code})), false)
            .await;
    assert_eq!(status, StatusCode::OK, "{handed}");
    assert_eq!(handed["status"], json!("approved"), "{handed}");
    let key = handed["key"].as_str().expect("key handed over");
    assert!(key.starts_with("oxploy_"), "{handed}");
    assert!(handed["key_id"].as_str().is_some_and(|s| !s.is_empty()), "{handed}");

    // Collected once: a second poll gets nothing.
    let (status, again) =
        send(&state, "POST", "/auth/cli/poll", Some(json!({"device_code":device_code})), false)
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{again}");
}
