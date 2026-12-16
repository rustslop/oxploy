//! P13.S04 acceptance, API side: an alert recorded in history is listed and
//! inspected over the API and can be closed; the routing coverage report
//! lists unrouted events; the weekly digest settings, preview, and manual
//! send endpoints answer. Real router on a migrated Postgres with an admin
//! session. (Delivery of the digest to a channel is proven in the
//! notifications crate tests against a fake sink.)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_notifications::alert_history::record_alert;
use oxploy_notifications::fanout::{FanoutReport, server_threshold_message};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use tower::ServiceExt;

const AUTH_TOKEN: &str = "test-session-token-for-alert-history";

async fn setup_auth(db: &DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;

    let now = Utc::now().naive_utc();
    let user_id = "test-admin-user-id";
    oxploy_infra::db::entities::user::ActiveModel {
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
    }
    .insert(db)
    .await
    .expect("failed to create test admin user");

    oxploy_infra::db::entities::session::ActiveModel {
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
    }
    .insert(db)
    .await
    .expect("failed to create test session");
}

async fn request(
    state: AppState,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state);
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let payload = body.map_or_else(Body::empty, |text| Body::from(text.to_owned()));
    let req = builder.body(payload).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let json = if text.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
    };
    (status, json)
}

#[tokio::test]
async fn alert_history_api_lists_inspects_and_closes() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    setup_auth(&db).await;

    let message = server_threshold_message("srv-1", "cpu", 99.0, 90.0);
    let record = record_alert(
        &db,
        oxploy_notifications::NotificationEvent::ServerThreshold,
        Some("server_metric"),
        Some("srv-1:cpu"),
        &message,
        FanoutReport { subscribed: 1, delivered: 1 },
    )
    .await
    .unwrap();

    let state = AppState::new_test(db);

    let (status, body) = request(state.clone(), "GET", "/notifications/alerts", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["data"][0]["id"], record.id);
    assert_eq!(body["data"][0]["state"], "open");

    let (status, body) =
        request(state.clone(), "GET", &format!("/notifications/alerts/{}", record.id), None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["body"].as_str().unwrap().contains("cpu"), "inspected alert body: {body}");

    let (status, body) =
        request(state.clone(), "GET", "/notifications/alerts/no-such-id", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown alert is a 404: {body}");

    let (status, body) = request(
        state.clone(),
        "POST",
        &format!("/notifications/alerts/{}/close", record.id),
        Some(r#"{"note":"acknowledged"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["state"], "closed");
    assert_eq!(body["resolution"], "manual");
    assert_eq!(body["resolution_note"], "acknowledged");

    let (status, body) = request(
        state.clone(),
        "GET",
        "/notifications/alerts?state=closed&event=server_threshold",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["data"][0]["id"], record.id);
}

#[tokio::test]
async fn alert_history_api_coverage_and_digest_endpoints() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    let state = AppState::new_test(db);

    // No channel is configured in this schema, so the report lists every
    // catalog event as unrouted.
    let (status, body) =
        request(state.clone(), "GET", "/notifications/routing/coverage", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["any_channel_configured"], false);
    assert_eq!(body["routed_count"], 0);
    assert_eq!(body["total_events"], 26);
    let unrouted: Vec<&str> =
        body["unrouted_events"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(unrouted.contains(&"backup_failed"), "unrouted list: {body}");
    assert!(unrouted.contains(&"weekly_digest"), "unrouted list: {body}");

    let (status, body) =
        request(state.clone(), "GET", "/notifications/digest/settings", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["cron_expression"], "0 0 8 * * Mon");

    let (status, body) = request(
        state.clone(),
        "PATCH",
        "/notifications/digest/settings",
        Some(r#"{"enabled":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], false);

    let (status, body) = request(state.clone(), "GET", "/notifications/digest/preview", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["window_start"].as_str().is_some_and(|s| !s.is_empty()), "preview window: {body}");
    assert_eq!(body["deployments"]["total"], 0);

    // Manual send is forced even while disabled; with no channel subscribed
    // it reports not sent rather than faking a delivery.
    let (status, body) = request(state.clone(), "POST", "/notifications/digest/send", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["sent"], false);
    assert_eq!(body["delivered"], 0);
    assert_eq!(body["subscribed"], 0);
}
