#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P16.S02: the resource-agnostic deploy API and global search.
//!
//! Acceptance: deploy by tag starts every tagged resource the token may
//! deploy; search never returns a resource the user cannot see. Also
//! proves GET /resources lists what POST /deploy takes, and that a
//! read-only token sees a resource as not deployable.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "res-admin-session-token";
const USER2_TOKEN: &str = "res-user2-session-token";
const ADMIN_USER: &str = "res-admin-user";
const USER2: &str = "res-user2";

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Res".to_string()),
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

async fn insert_api_key(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    owner: &str,
    raw: &str,
    scopes: Value,
) {
    let now = chrono::Utc::now().naive_utc();
    let body = raw.strip_prefix("oxploy_").unwrap_or(raw);
    let prefix = &body[..8];
    oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(id.to_string()),
        name: Set(Some(id.to_string())),
        start: Set(Some(prefix.to_string())),
        prefix: Set(Some(prefix.to_string())),
        key: Set(oxploy_auth::hash_api_key(raw)),
        config_id: Set("default".to_string()),
        reference_id: Set(owner.to_string()),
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
        scopes: Set(Some(scopes)),
        legacy_root_warning: Set(false),
        limit_projects: Set(None),
        limit_services: Set(None),
        expiration_warning_sent_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

fn app_of(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

#[derive(Clone, Copy)]
enum Cred<'a> {
    Cookie(&'a str),
    Bearer(&'a str),
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    cred: Cred<'_>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    match cred {
        Cred::Cookie(token) => {
            builder = builder.header("cookie", format!("__Host-oxploy_session={token}"));
        }
        Cred::Bearer(token) => builder = builder.header("authorization", format!("Bearer {token}")),
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app_of(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"_raw": text}));
    (status, value)
}

async fn admin(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(state, method, uri, body, Cred::Cookie(ADMIN_TOKEN)).await
}

struct Fixture {
    state: AppState,
    app_a: String,
    app_b: String,
}

async fn fixture() -> Fixture {
    let db = create_test_db_core().await;
    insert_user(&db, ADMIN_USER, "res-admin@test", "admin").await;
    insert_session(&db, "res-admin-session", ADMIN_USER, ADMIN_TOKEN).await;
    insert_user(&db, USER2, "res-user2@test", "member").await;
    insert_session(&db, "res-user2-session", USER2, USER2_TOKEN).await;
    insert_user(&db, "res-owner-a", "res-owner-a@test", "member").await;
    let state = AppState::new_test(db);

    let (status, org) = admin(
        &state,
        "POST",
        "/organizations",
        Some(json!({"name":"Org A","owner_id":"res-owner-a"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_a = org["id"].as_str().unwrap().to_owned();
    let (status, org) =
        admin(&state, "POST", "/organizations", Some(json!({"name":"Org B","owner_id":USER2})))
            .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_b = org["id"].as_str().unwrap().to_owned();

    let (status, project) = admin(
        &state,
        "POST",
        "/projects",
        Some(json!({"name":"Alpha Project","organization_id":org_a})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_a = project["id"].as_str().unwrap().to_owned();
    let (status, project) = admin(
        &state,
        "POST",
        "/projects",
        Some(json!({"name":"Beta Project","organization_id":org_b})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_b = project["id"].as_str().unwrap().to_owned();

    let (status, app) = admin(&state, "POST", "/applications", Some(json!({"name":"searchable-app","description":"needle in a description","project_id":project_a}))).await;
    assert_eq!(status, StatusCode::OK, "{app}");
    let app_a = app["id"].as_str().unwrap().to_owned();
    let (status, app) = admin(
        &state,
        "POST",
        "/applications",
        Some(json!({"name":"searchable-other","project_id":project_b})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{app}");
    let app_b = app["id"].as_str().unwrap().to_owned();

    // Tag on org A projects only.
    let (status, tag) =
        admin(&state, "POST", "/tags", Some(json!({"name":"deployme","organization_id":org_a})))
            .await;
    assert_eq!(status, StatusCode::OK, "{tag}");
    let tag_id = tag["id"].as_str().unwrap().to_owned();
    let (status, assigned) = admin(
        &state,
        "POST",
        &format!("/tags/{tag_id}/assign"),
        Some(json!({"project_id":project_a})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{assigned}");

    Fixture { state, app_a, app_b }
}

fn hit_ids(value: &Value) -> Vec<String> {
    value["data"].as_array().map_or_default(|items| {
        items.iter().filter_map(|i| i["id"].as_str().map(str::to_owned)).collect()
    })
}

#[tokio::test]
async fn search_never_returns_a_resource_the_caller_cannot_read() {
    if skip_without_database().await {
        return;
    }
    let f = fixture().await;

    // Admin (platform) sees both orgs' searchable apps.
    let (status, body) = admin(&f.state, "GET", "/search?q=searchable", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = hit_ids(&body);
    assert!(ids.contains(&f.app_a), "admin search misses app A: {body}");
    assert!(ids.contains(&f.app_b), "admin search misses app B: {body}");

    // User2 belongs only to org B: org A's app must not be named, even
    // though its description matches the needle.
    let (status, body) =
        send(&f.state, "GET", "/search?q=searchable", None, Cred::Cookie(USER2_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = hit_ids(&body);
    assert!(ids.contains(&f.app_b), "user2 misses own app: {body}");
    assert!(!ids.contains(&f.app_a), "search leaked another org's app: {body}");

    // Description match works for the owner side.
    let (status, body) = admin(&f.state, "GET", "/search?q=needle", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(hit_ids(&body).contains(&f.app_a), "description search misses app A: {body}");
}

#[tokio::test]
async fn deploy_by_tag_and_id_queues_only_what_the_caller_may_deploy() {
    if skip_without_database().await {
        return;
    }
    let f = fixture().await;

    // By tag as admin: the tagged project's app is queued, the untagged
    // org B app is not in the answer at all.
    let (status, body) = admin(&f.state, "POST", "/deploy", Some(json!({"tag":"deployme"}))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let deployed: Vec<String> = body["deployments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["resource_id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(deployed, vec![f.app_a.clone()], "{body}");
    assert!(body["skipped"].as_array().unwrap().is_empty(), "{body}");
    assert!(
        body["deployments"][0]["deployment_id"].as_str().is_some_and(|s| !s.is_empty()),
        "{body}"
    );
    assert!(body["deployments"][0]["job_id"].as_str().is_some_and(|s| !s.is_empty()), "{body}");

    // By id as admin.
    let (status, body) = admin(
        &f.state,
        "POST",
        "/deploy",
        Some(json!({"resource_id":f.app_a,"resource_type":"application"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["deployments"].as_array().unwrap().len(), 1, "{body}");

    // By tag as user2 (org B only): org A's tag is not theirs, so it is
    // not found and nothing of org A is named.
    let (status, body) = send(
        &f.state,
        "POST",
        "/deploy",
        Some(json!({"tag":"deployme"})),
        Cred::Cookie(USER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // By id of the other org's app as user2: hidden, answered 404.
    let (status, body) = send(
        &f.state,
        "POST",
        "/deploy",
        Some(json!({"resource_id":f.app_a})),
        Cred::Cookie(USER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // GET /resources lists what POST /deploy takes.
    let (status, body) = admin(&f.state, "GET", "/resources?tag=deployme", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Vec<String> = body
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(listed, vec![f.app_a.clone()], "{body}");
    assert_eq!(body.as_array().unwrap()[0]["deployable"], json!(true), "{body}");

    // A read-only API token reads the resource, sees deployable=false,
    // and the token guard refuses the deploy itself.
    insert_api_key(
        &f.state.db,
        "res-read-key",
        ADMIN_USER,
        "oxploy_readonlyreskey1",
        json!(["read"]),
    )
    .await;
    let (status, body) =
        send(&f.state, "GET", "/resources", None, Cred::Bearer("oxploy_readonlyreskey1")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let item = body
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == f.app_a.as_str())
        .expect("read token lists app A");
    assert_eq!(item["deployable"], json!(false), "{item}");
    let (status, body) = send(
        &f.state,
        "POST",
        "/deploy",
        Some(json!({"tag":"deployme"})),
        Cred::Bearer("oxploy_readonlyreskey1"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // A deploy-scoped token owned by user2 still cannot reach org A's tag.
    insert_api_key(
        &f.state.db,
        "res-deploy-key",
        USER2,
        "oxploy_deployreskey99",
        json!(["deploy"]),
    )
    .await;
    let (status, body) = send(
        &f.state,
        "POST",
        "/deploy",
        Some(json!({"tag":"deployme"})),
        Cred::Bearer("oxploy_deployreskey99"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
