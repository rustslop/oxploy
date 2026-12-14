#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P16.S04 (settings half): scheduled auto-update settings and the
//! update-status read. The container swap itself needs a panel running
//! as a container from a published image; no release is published, so
//! that half is recorded as blocked in the plan, not faked here.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};
use std::sync::Arc;

const ADMIN_TOKEN: &str = "upd-admin-session";
const MEMBER_TOKEN: &str = "upd-member-session";

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Upd".to_string()),
        last_name: Set(role.to_string()),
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
        role: Set(role.to_string()),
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

async fn make_state(data_dir: &str) -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db, "upd-admin", "upd-admin@test", "admin").await;
    insert_session(&db, "upd-admin-session", "upd-admin", ADMIN_TOKEN).await;
    insert_user(&db, "upd-member", "upd-member@test", "member").await;
    insert_session(&db, "upd-member-session", "upd-member", MEMBER_TOKEN).await;
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: data_dir.to_string(), ..AppConfig::default() });
    state
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    token: &str,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"));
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

fn temp_dir(label: &str) -> String {
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("oxploy-{label}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.to_string_lossy().into_owned()
}

#[tokio::test]
async fn auto_update_settings_default_persist_and_validate_window() {
    if skip_without_database().await {
        return;
    }
    let state = make_state(&temp_dir("upd-auto")).await;

    let (status, body) = send(&state, "GET", "/settings/auto-update", None, ADMIN_TOKEN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], json!(false), "{body}");
    assert_eq!(body["window"], json!("04:00-05:00"), "{body}");
    assert_eq!(body["backupBeforeUpdate"], json!(true), "{body}");

    let (status, body) = send(
        &state,
        "PUT",
        "/settings/auto-update",
        Some(json!({"enabled":true,"window":"02:30-03:30","backup_before_update":false})),
        ADMIN_TOKEN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], json!(true), "{body}");
    assert_eq!(body["window"], json!("02:30-03:30"), "{body}");
    assert_eq!(body["backupBeforeUpdate"], json!(false), "{body}");

    let (status, body) = send(&state, "GET", "/settings/auto-update", None, ADMIN_TOKEN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["window"], json!("02:30-03:30"), "{body}");
    assert_eq!(body["enabled"], json!(true), "{body}");

    let (status, body) =
        send(&state, "PUT", "/settings/auto-update", Some(json!({"window":"soon"})), ADMIN_TOKEN)
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = send(&state, "GET", "/settings/auto-update", None, MEMBER_TOKEN).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn update_status_reads_the_last_update_from_the_data_dir() {
    if skip_without_database().await {
        return;
    }
    let data_dir = temp_dir("upd-status");
    let state = make_state(&data_dir).await;
    oxploy_infra::update::write_status(
        &data_dir,
        &oxploy_infra::update::UpdateStatus {
            id: "upd-test-1".to_string(),
            started_at: 1_700_000_000,
            finished_at: Some(1_700_000_600),
            from_image: "ghcr.io/hmziqrs/oxploy:v1".to_string(),
            to_image: "ghcr.io/hmziqrs/oxploy:v2".to_string(),
            to_image_pinned: Some("ghcr.io/hmziqrs/oxploy@sha256:abc".to_string()),
            stage: oxploy_infra::update::Stage::Restoring,
            outcome: Some(oxploy_infra::update::Outcome::RolledBack),
            error: Some("the new panel did not answer".to_string()),
            backup: Some(format!("{data_dir}/update/before-update.dump")),
            automatic: false,
        },
    )
    .unwrap();

    let (status, body) = send(&state, "GET", "/settings/update-status", None, ADMIN_TOKEN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let last = &body["last"];
    assert_eq!(last["outcome"], json!("rolled_back"), "{body}");
    assert_eq!(last["stage"], json!("restoring"), "{body}");
    assert_eq!(last["fromImage"], json!("ghcr.io/hmziqrs/oxploy:v1"), "{body}");
    assert_eq!(last["toImage"], json!("ghcr.io/hmziqrs/oxploy:v2"), "{body}");
    assert!(last["backup"].as_str().unwrap_or_default().ends_with("before-update.dump"), "{body}");
}
