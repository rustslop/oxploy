#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! SCIM 2.0 provisioning handler tests (IAM-020, RFC 7644 §3.3).
//!
//! The router under test is cloud-gated, so this file is too: without
//! `--features cloud` it compiles to nothing and the default test build
//! stays green. Run with:
//! `cargo test -p oxploy-api --features cloud scim_`

#![cfg(feature = "cloud")]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const SCIM_TOKEN: &str = "scim-bearer-token-for-api-tests";

/// A state with one SCIM provider whose bearer token is [`SCIM_TOKEN`].
async fn scim_state() -> AppState {
    let db = create_test_db_core().await;
    let provider = oxploy_infra::db::entities::scim_provider::ActiveModel {
        id: Set("test-scim-provider-id".to_string()),
        provider_id: Set("okta".to_string()),
        scim_token: Set(oxploy_auth::hash_session_token(SCIM_TOKEN)),
        organization_id: Set(None),
    };
    provider.insert(&db).await.unwrap();
    AppState::new_test(db)
}

/// POST /scim/v2/Users with the provider bearer token; returns
/// (status, Location header, parsed body).
async fn post_user(state: &AppState, body: &str) -> (StatusCode, Option<String>, Value) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/scim/v2/Users")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {SCIM_TOKEN}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let location =
        resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, location, json)
}

async fn find_user_by_email(
    db: &sea_orm::DatabaseConnection,
    email: &str,
) -> oxploy_infra::db::entities::user::Model {
    oxploy_infra::db::services::auth::find_user_by_email(db, email)
        .await
        .unwrap()
        .expect("provisioned user must exist")
}

/// RFC 7644 §3.3: the `201` body is the created resource. A user created
/// with `"active": false` is persisted banned, so the response must report
/// `active: false` — an IdP reconciling on the reply would otherwise see an
/// active user that is actually banned (audit finding, scim.rs `create_user`
/// serialized the stale pre-ban model).
#[tokio::test]
async fn scim_create_user_with_active_false_answers_201_with_active_false() {
    let state = scim_state().await;
    let (status, location, body) =
        post_user(&state, r#"{"userName":"inactive@acme.com","active":false}"#).await;

    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["userName"], json!("inactive@acme.com"), "body: {body}");
    assert_eq!(body["active"], json!(false), "201 must reflect the banned state: {body}");
    assert_eq!(body["schemas"][0], json!("urn:ietf:params:scim:schemas:core:2.0:User"));
    let location = location.expect("201 must carry a Location header (RFC 7644 §3.3)");
    assert!(
        location.contains("/scim/v2/Users/"),
        "Location must point at the created User: {location}"
    );

    // The persistence side of the contract: the row really is banned, and
    // the id the Location points at is the row's id.
    let user = find_user_by_email(&state.db, "inactive@acme.com").await;
    assert_eq!(user.banned, Some(true), "the user must be persisted banned");
    assert!(
        location.ends_with(&user.id),
        "Location {location} must end with the user id {}",
        user.id
    );
}

/// The default path: no `active` (or `active: true`) provisions an unbanned
/// user and the `201` reports `active: true`.
#[tokio::test]
async fn scim_create_user_without_active_defaults_to_active() {
    let state = scim_state().await;
    let (status, _location, body) = post_user(&state, r#"{"userName":"live@acme.com"}"#).await;

    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["active"], json!(true), "body: {body}");

    let user = find_user_by_email(&state.db, "live@acme.com").await;
    assert_ne!(user.banned, Some(true), "user must not be banned");
}

/// The bearer gate: without a valid SCIM token the protocol surface is
/// closed (this is what makes the provider-token lookup part of the
/// contract under test, not a precondition assumed).
#[tokio::test]
async fn scim_create_user_without_token_is_unauthorized() {
    let state = scim_state().await;
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/scim/v2/Users")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"userName":"x@acme.com"}"#))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}
