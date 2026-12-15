//! Local-only backups and the compression CPU setting (P08.S03, BAK-016/017)
//! at the API: a backup with no destination is a local one, WAL archiving
//! and a replica refuse it, and the CPU percentage is validated and kept.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_infra;
use oxploy_test_support::skip_without_database;

const AUTH_TOKEN: &str = "test-session-token-for-integration-tests";

fn into_service(state: AppState) -> axum::Router {
    routers::build_api_v1(&state).with_state(state)
}

async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn send(
    state: AppState,
    method: &str,
    uri: &str,
    json: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"));
    if json.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let request = builder.body(Body::from(json.unwrap_or("{}").to_string())).unwrap();
    let response = tower::ServiceExt::oneshot(into_service(state), request).await.unwrap();
    let status = response.status();
    let body = body_text(response.into_body()).await;
    (status, body)
}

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
    session.insert(db).await.expect("failed to create test session");
}

async fn make_state() -> AppState {
    let db = create_test_db_infra().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

/// P08.S03, BAK-016: a backup created with no destination and no inline
/// credentials is local: it answers with an empty destination and lists
/// no files from its empty local store.
#[tokio::test]
async fn a_backup_without_a_destination_is_local() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = send(
        state.clone(),
        "POST",
        "/backups",
        Some(r#"{"service_type":"web-server","service_id":""}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let created: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["destination_id"], "", "a local backup keeps no destination: {body}");
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, body) = send(state.clone(), "GET", &format!("/backups/{id}/files"), None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let files: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(files["total"], 0, "an empty local store lists nothing: {body}");
}

/// P08.S03: a local backup refuses WAL archiving and a replica, which both
/// need a destination; the compression CPU percentage is range-checked.
#[tokio::test]
async fn a_local_backup_refuses_wal_and_replica_and_bounds_the_cpu_setting() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, body) = send(
        state.clone(),
        "POST",
        "/backups",
        Some(r#"{"service_type":"postgres","service_id":"pg-1","wal_archiving":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "WAL on a local backup: {body}");
    let (status, body) = send(
        state.clone(),
        "POST",
        "/backups",
        Some(r#"{"service_type":"web-server","service_id":"","replica_destination_id":"dest-1"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a replica on a local backup: {body}");
    for bad in ["0", "101", "-1"] {
        let payload = format!(
            r#"{{"service_type":"web-server","service_id":"","compression_cpu_percentage":{bad}}}"#
        );
        let (status, body) = send(state.clone(), "POST", "/backups", Some(&payload)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "cpu {bad}: {body}");
    }
    let (status, body) = send(
        state.clone(),
        "POST",
        "/backups",
        Some(r#"{"service_type":"web-server","service_id":"","compression_cpu_percentage":50}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let created: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["compression_cpu_percentage"], 50, "the setting is kept: {body}");
}
