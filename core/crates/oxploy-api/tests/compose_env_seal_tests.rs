//! A sealed compose value comes back as it was sealed (P15.S08, ENV-013).
//!
//! Through the real API on a migrated Postgres with a data key: a value
//! with a space and one with a quote, added through
//! POST /compose/{id}/env-vars, are the same from
//! GET /compose/{id}/env-vars and from GET /compose/{id}/environment, the
//! stored blob and the env_var row hold them sealed, and a blob written in
//! the older form (the encoded .env text sealed) still reads right.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, Set};
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-compose-env-seal-tests";
const USER_ID: &str = "test-admin-user-id";

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    let now = Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(USER_ID.to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@seal.test".to_string()),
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
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("seal-session".to_string()),
        user_id: Set(USER_ID.to_string()),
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
    .unwrap();
}

async fn state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

async fn call(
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
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"_raw": text}));
    (status, value)
}

async fn new_compose(state: &AppState) -> (String, String) {
    let (status, org) = call(
        state,
        "POST",
        "/organizations",
        Some(json!({"name": "Seal Org", "owner_id": USER_ID})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let (status, project) = call(
        state,
        "POST",
        "/projects",
        Some(json!({"name": "Seal Project", "organization_id": org["id"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let (status, compose) = call(
        state,
        "POST",
        "/compose",
        Some(json!({"name": "seal-stack", "project_id": project["id"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{compose}");
    (compose["id"].as_str().unwrap().to_owned(), project["id"].as_str().unwrap().to_owned())
}

fn values_of(list: &Value) -> Vec<(String, String)> {
    list["variables"]
        .as_array()
        .expect("a variables list")
        .iter()
        .map(|row| {
            (row["key"].as_str().unwrap().to_owned(), row["value"].as_str().unwrap().to_owned())
        })
        .collect()
}

#[tokio::test]
async fn compose_env_seal_space_and_quote_values_round_trip() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    assert!(state.encryption_key.is_some(), "the test state carries a data key");
    let (compose_id, _) = new_compose(&state).await;

    let spaced = "two words here";
    let quoted = "say \"hi\" there";
    for (key, value) in [("SPACED", spaced), ("QUOTED", quoted)] {
        let (status, body) = call(
            &state,
            "POST",
            &format!("/compose/{compose_id}/env-vars"),
            Some(json!({"key": key, "value": value})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["key"], key);
        assert_eq!(body["value"], value, "the add answer carries the value as written");
    }

    // The variable list reads both back whole.
    let (status, list) =
        call(&state, "GET", &format!("/compose/{compose_id}/env-vars"), None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let listed = values_of(&list);
    assert!(listed.contains(&("SPACED".to_owned(), spaced.to_owned())), "{listed:?}");
    assert!(listed.contains(&("QUOTED".to_owned(), quoted.to_owned())), "{listed:?}");

    // The older environment route reads the revealed blob back whole.
    let (status, env) =
        call(&state, "GET", &format!("/compose/{compose_id}/environment"), None).await;
    assert_eq!(status, StatusCode::OK, "{env}");
    let revealed = oxploy_domain::env::parse_stored_env(env["env"].as_str().unwrap());
    assert!(revealed.contains(&("SPACED".to_owned(), spaced.to_owned())), "{revealed:?}");
    assert!(revealed.contains(&("QUOTED".to_owned(), quoted.to_owned())), "{revealed:?}");

    // At rest both the blob and the env_var row hold the values sealed.
    let row = oxploy_infra::db::entities::compose::Entity::find_by_id(compose_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .expect("the compose row");
    let blob = row.env.clone().expect("the stored blob");
    assert!(blob.contains("SPACED=enc:") && blob.contains("QUOTED=enc:"), "sealed blob: {blob}");
    assert!(!blob.contains(spaced) && !blob.contains(quoted), "plaintext at rest: {blob}");
    let records = oxploy_infra::db::entities::env_var::Entity::find()
        .filter(oxploy_infra::db::entities::env_var::Column::ResourceId.eq(compose_id.clone()))
        .all(&state.db)
        .await
        .unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    for record in &records {
        assert!(record.value.starts_with("enc:"), "sealed row: {:?}", record.value);
        assert!(
            !record.value.contains("words") && !record.value.contains("say"),
            "{:?}",
            record.value
        );
    }

    // A blob written before P15.S08 sealed the encoded .env text of the
    // value: seal the quoted line text and plant it as the whole blob.
    let key = state.encryption_key.as_deref().expect("the key");
    let legacy_plain = oxploy_api::crypto::encrypt_value(Some(key), "\"two words here\"").unwrap();
    let mut active = row.into_active_model();
    active.env = Set(Some(format!("LEGACY={legacy_plain}")));
    active.update(&state.db).await.unwrap();
    let (status, env) =
        call(&state, "GET", &format!("/compose/{compose_id}/environment"), None).await;
    assert_eq!(status, StatusCode::OK, "{env}");
    let revealed = oxploy_domain::env::parse_stored_env(env["env"].as_str().unwrap());
    assert_eq!(revealed, [("LEGACY".to_owned(), spaced.to_owned())], "{revealed:?}");
}
