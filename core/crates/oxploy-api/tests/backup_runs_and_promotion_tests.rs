//! Volume backup run history and the encrypted promotion bundle at the API.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_infra;
use oxploy_test_support::skip_without_database;
use serde_json::json;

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

async fn json_of(
    state: &AppState,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let (status, text) = send(state.clone(), method, uri, Some(&body.to_string())).await;
    (status, serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)))
}

#[tokio::test]
async fn the_runs_of_a_volume_backup_are_listed() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, destination) = json_of(
        &state,
        "POST",
        "/destinations",
        json!({
            "name": "runs", "access_key": "a", "secret_access_key": "s",
            "bucket": "b", "region": "us-east-1", "endpoint": "http://127.0.0.1:9",
            "organization_id": "org_1",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{destination}");
    let (status, created) = json_of(
        &state,
        "POST",
        "/volume-backups",
        json!({
            "name": "nightly", "volume_name": "data", "prefix": "p", "service_type": "application",
            "app_name": "app", "cron_expression": "0 3 * * *",
            "destination_id": destination["id"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();

    let (status, queued) =
        json_of(&state, "POST", &format!("/volume-backups/{id}/run"), json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");

    let (status, runs) =
        json_of(&state, "GET", &format!("/volume-backups/{id}/executions"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{runs}");
    assert_eq!(runs["total"], 1, "{runs}");
    assert_eq!(runs["data"][0]["volume_backup_id"], id.as_str(), "{runs}");
    assert_eq!(runs["data"][0]["status"], "queued", "{runs}");

    let (status, body) = json_of(&state, "GET", "/volume-backups/none/executions", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn a_promotion_bundle_carries_no_variable_in_clear() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let organization = oxploy_infra::db::services::core::create_organization(
        &state.db,
        "Promoted".to_owned(),
        "test-admin-user-id".to_owned(),
    )
    .await
    .unwrap();
    let (status, server) = json_of(
        &state,
        "POST",
        "/servers",
        json!({
            "name": "promoted-node", "ip_address": "203.0.113.10", "username": "root",
            "organization_id": organization.id,
        }),
    )
    .await;
    let id = server["id"].as_str().unwrap_or_default().to_owned();
    assert_eq!(status, StatusCode::OK, "{server}");
    let export = format!("/servers/{id}/federation/promote-bundle");

    let (status, body) =
        json_of(&state, "POST", &export, json!({ "confirm": true, "password": "short" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, bundle) = json_of(
        &state,
        "POST",
        &export,
        json!({ "confirm": true, "password": "correct horse battery" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    assert!(bundle["payload"]["sealed"]["ciphertext"].is_string(), "{bundle}");
    assert!(!bundle.to_string().contains("promoted-node"), "{bundle}");

    let import = "/federation/promote/import";
    for body in
        [json!({ "bundle": bundle }), json!({ "bundle": bundle, "password": "the wrong password" })]
    {
        let (status, refused) = json_of(&state, "POST", import, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    }
    let (status, imported) = json_of(
        &state,
        "POST",
        import,
        json!({ "bundle": bundle, "password": "correct horse battery" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
}
