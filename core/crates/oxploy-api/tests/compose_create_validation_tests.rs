#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `POST /compose` refuses a source or trigger type that names nothing
//! (CMP-041, CMP-043; P06.S27, P06.S29): a 400 naming the field, and no
//! compose row made for it.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::ActiveModelTrait;
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-compose-create-validation-tests";

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::Set;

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

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

async fn send(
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
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

async fn project_id(state: &AppState) -> String {
    let (status, user) = send(
        state,
        "POST",
        "/users",
        Some(json!({"email":"owner@example.com","password":"secret123"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{user}");
    let owner = user["id"].as_str().unwrap();
    let (status, org) =
        send(state, "POST", "/organizations", Some(json!({"name":"Org","owner_id":owner}))).await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org = org["id"].as_str().unwrap();
    let (status, project) = send(
        state,
        "POST",
        "/projects",
        Some(json!({"name":"Commit Project","organization_id":org})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    project["id"].as_str().unwrap().to_owned()
}

async fn compose_count(state: &AppState) -> usize {
    let (_, body) = send(state, "GET", "/compose?limit=100", None).await;
    body.get("data").and_then(Value::as_array).map_or(0, Vec::len)
}

#[tokio::test]
async fn compose_source_type_unknown_is_refused_and_creates_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project = project_id(&state).await;
    let before = compose_count(&state).await;
    let (status, body) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "badsrc", "project_id": project, "compose_source_type": "docker",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("compose_source_type"), "the refusal must name the field: {body}");
    assert_eq!(
        compose_count(&state).await,
        before,
        "no compose may be made for a misspelled source type"
    );

    // Each named source is kept, and the two defaults stay raw.
    for source in ["github", "gitlab", "bitbucket", "gitea", "git", "raw"] {
        let (status, created) = send(&state, "POST", "/compose", Some(json!({
            "name": format!("src-{source}"), "project_id": project, "compose_source_type": source,
        }))).await;
        assert_eq!(status, StatusCode::OK, "{source}: {created}");
        assert_eq!(created["compose_source_type"], json!(source), "{created}");
    }
    let (status, created) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "src-default-content", "project_id": project, "compose_content": "services: {}
        ",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["compose_source_type"], json!("raw"));
    let (status, created) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "src-default-empty", "project_id": project,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["compose_source_type"], json!("raw"));
}

#[tokio::test]
async fn trigger_type_unknown_is_refused_and_creates_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project = project_id(&state).await;
    let before = compose_count(&state).await;
    let (status, body) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "badtrig", "project_id": project, "trigger_type": "pus",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("trigger_type"), "the refusal must name the field: {body}");
    assert_eq!(compose_count(&state).await, before);

    for (name, trigger) in
        [("trig-push", Some("push")), ("trig-tag", Some("tag")), ("trig-none", None)]
    {
        let mut body = json!({ "name": name, "project_id": project });
        if let Some(trigger) = trigger {
            body["trigger_type"] = json!(trigger);
        }
        let (status, created) = send(&state, "POST", "/compose", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{name}: {created}");
    }
}

#[tokio::test]
async fn github_app_account_with_a_loopback_github_url_is_made() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let user_id = "test-admin-user-id".to_owned();
    let (status, org) = send(
        &state,
        "POST",
        "/organizations",
        Some(json!({"name":"Admin Org","owner_id":user_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_id = org["id"].as_str().unwrap().to_owned();
    let (status, provider) = send(&state, "POST", "/git-providers", Some(json!({
        "name": "fake-github", "provider_type": "github", "organization_id": org_id, "user_id": user_id,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    let provider_id = provider["id"].as_str().unwrap().to_owned();
    let key = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDK2VWWCHxcDWQv\nJSwpfOvHburILOWs5wWnQ0GziZ1P3nWU1IKZnTEmByI0mILn3sYLk4dk9t0vu9HS\njwMm+98Aj/FSQh2bTpxm5EsZ2NuRBIkOSgvWysJC1AjchKQWgbyDclq76I2DsXuM\n6ZKYx3Vcn12DEwVLSLZCO+hEy5p3PV2lOHnDolA9usbfTj6BbKdupauQwAZGqAoT\njeVj3573b0G15Zw+3CwSLxsNQG28j1/P1hcH0jClz+E0583wwG0TgXgwYLTK8Ikj\nFwNy5ngtDozOtrtWGnC8lHsjgjq25j09q1AeflXDAAQSjxyMkQ1R1qarzL6k1b+e\n3yuz5M0lAgMBAAECggEAL9AVh9U9NtdjN2ecJrVOwAXpakCG7H/RydClEmQMA/Ds\nJyYGGJ5AIPYKfno6VNwiM0VVYxt7HE65kNdrx0sUD8Zd++UgpGRdojUKbK+8ZUy7\n33Xdn4XQTz86TXwoTzPKUvNn5qXUgWeatyaxCrjs9WWM/aHEnC+p4ifLwjd5k8Qj\nu3JQQd0AFCoUF2Aw0eHReO4EHMY772Iity85BRhT9IOnM0fyEjLL2bbcTzhhbirp\nGrcZI/qXq2RNNoXEMrYUBgkKuw7dcjbTHZIZgWpailiHKn4J0bkj4F/IOrZffidW\nz801cMxY9rcevqTXyvvvyigYQZHi9He0Ru7udPaN0QKBgQD64dWCsxORWqSw1MQf\n0FqRnFn/4Gm7V0M03WoESgWsHk0dkJB27ERLfwJvYs3781FyTikl4PeBCJp9rs9A\n/gm0zdKg13hsoj3tVNO+OPIaSaJLdLV1u7bukRs+CkZwo30HzHOkYAd1cjXq14UJ\nQHZTypuS5YybHyVLZWKDokEFqQKBgQDO/KjY0T9OtwjbcUINWxuoe1uSMAVGl1xh\nHhQIZ7XaeRZHukG9++GQo2/Jr2QGLF8b9N2xEufZpl+c91fA5wrUFB0/3exK02dw\njcjqiNDlAcpYFqCGsdBz7xtDkfPWZZh5MhOp40ZdaQZlu2o4bAkLvd8WCKc54XBf\nkKDzm2WBHQKBgE+6UxrtA+vubWYQx58AnLeng2Zwj8lMavwy3Q0t5O2U15bsqSxR\n20ZOv5xcPu+xnJGBy0vRWXZ1IHuOgSi7UqRVwHkC4K9NQ/bXPU83U6ENA3mNRll6\n5SCdlpW5uDb1jbdbvuhe6B/nwsC16v5MsQ3h1lzxfCST2ktClfMVLiq5AoGBAK4V\nY7DO8+6xFDrzm3j+KlnePhrKVnWTcbegg3q6NwFjG7EB3q75fDGYs7kt0PM8OFWb\n8SQvYV31hq7OfDiaWMobjKodbNFV0cahCNzwarhgdBz4EtSWElqfPA/tXeXwlnc/\n/bfBlXmUjjPbly+S9VyxuUGfz31ntIo7apLYHFulAoGARpirTs79eNaTFst7ElXe\naiXYd7zjhgxtC4I83fZDWELndAuntoDsLJs8HDrsKpgRpHpJbOgGMOfr4ZWCfjwc\n4u3tCM1dB4Axr5WcKs4tlpEKyP9a8RPhDi/kJ0i4xW4CYwnrUAoa9KyjCxAraGPD\nCJirYEeD3ugcDFER5i+iU5k=\n-----END PRIVATE KEY-----\n";
    let (status, account) = send(
        &state,
        "POST",
        &format!("/github/{provider_id}/account"),
        Some(json!({
            "github_app_id": 12345, "github_installation_id": "6789",
            "github_url": "http://127.0.0.1:39337", "github_private_key": key,
        })),
    )
    .await;
    assert!(matches!(status, StatusCode::OK | StatusCode::CREATED), "{account}");
    assert!(!account["github_id"].as_str().unwrap_or_default().is_empty(), "{account}");
}
