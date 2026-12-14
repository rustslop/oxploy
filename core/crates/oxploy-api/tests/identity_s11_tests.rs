#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::json;

/// `expect` for anonymous calls (the CLI side of the flow has no session).
async fn expect_anon(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<&str>,
    want: StatusCode,
) -> serde_json::Value {
    let (status, value) = call(state, method, uri, None, body).await;
    assert_eq!(status, want, "{method} {uri}: {value}");
    value
}

// ------------------------------------------------------------------ P14.S11

/// IAM-037: on a fresh panel, register and admin/setup without the setup
/// token answer 403; with it, the first administrator owns the Default
/// Organization and the token is spent.
#[tokio::test]
async fn setup_token_gates_first_admin_and_is_spent() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    let s = &state;

    let raw = oxploy_infra::setup::issue_setup_token(&s.db).await.unwrap().expect("token issued");

    let creds = json!({ "email": "first@p14.test", "password": PASSWORD });
    let (status, body) = call(s, "POST", "/auth/register", None, Some(&creds.to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "register without token: {body}");

    let (status, _body) = call(s, "POST", "/admin/setup", None, Some(&creds.to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "admin/setup without token");

    let mut wrong = creds.clone();
    wrong["setup_token"] = json!("AAAAAA-AAAAAA-AAAAAA-AAAAAA");
    let (status, _) = call(s, "POST", "/auth/register", None, Some(&wrong.to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "register with a wrong token");

    let mut good = creds.clone();
    good["setup_token"] = json!(raw);
    let (status, body) = call(s, "POST", "/auth/register", None, Some(&good.to_string())).await;
    assert_eq!(status, StatusCode::OK, "register with the token: {body}");

    // The administrator owns the Default Organization as a member (IAM-039).
    let user = oxploy_infra::db::entities::user::Entity::find()
        .filter(oxploy_infra::db::entities::user::Column::Email.eq("first@p14.test"))
        .one(&s.db)
        .await
        .unwrap()
        .expect("admin created");
    assert_eq!(user.role, "admin");
    let memberships = oxploy_infra::db::entities::member::Entity::find()
        .filter(oxploy_infra::db::entities::member::Column::UserId.eq(&user.id))
        .all(&s.db)
        .await
        .unwrap();
    assert_eq!(memberships.len(), 1, "one membership: {memberships:?}");
    assert_eq!(memberships[0].role, "owner");
    let org = oxploy_infra::db::entities::organization::Entity::find_by_id(
        &memberships[0].organization_id,
    )
    .one(&s.db)
    .await
    .unwrap()
    .unwrap();
    assert_eq!(org.name, "Default Organization");

    // The token row is spent, and a second first-admin attempt is refused.
    let token_row = oxploy_infra::db::entities::setup_token::Entity::find_by_id("default")
        .one(&s.db)
        .await
        .unwrap();
    assert!(token_row.is_none(), "the setup token must be spent");
    let mut again = creds.clone();
    again["setup_token"] = json!(raw);
    again["email"] = json!("second@p14.test");
    let (status, body) = call(s, "POST", "/admin/setup", None, Some(&again.to_string())).await;
    assert_eq!(status, StatusCode::CONFLICT, "second admin/setup: {body}");
}

/// IAM-035: with the setting on, a destructive request from a session
/// answers 403 until `POST /auth/step-up` proves the password; the grant in
/// `x-oxploy-step-up` then lets it through. A wrong password grants nothing.
#[tokio::test]
async fn step_up_blocks_delete_until_password_confirmed() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    add_credentials(&s.db, &c.owner1_id, PASSWORD).await;

    expect(
        s,
        "PUT",
        "/settings/step-up",
        &c.platform_token,
        Some(r#"{"enabled":true}"#),
        StatusCode::OK,
    )
    .await;

    // A fresh empty project to destroy (p2 has children; a plain delete of
    // it is the handler's business, not this test's).
    let probe = expect(
        s,
        "POST",
        "/projects",
        &c.owner1_token,
        Some(&json!({ "name": "step-up-probe", "organization_id": c.org1 }).to_string()),
        StatusCode::OK,
    )
    .await;
    let probe = probe["id"].as_str().unwrap().to_owned();

    // A DELETE without a grant is refused before the handler runs.
    let (status, body) =
        call(s, "DELETE", &format!("/projects/{probe}"), Some(&c.owner1_token), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("step-up"), "{body}");

    // Wrong password: no grant.
    let (status, _) = call(
        s,
        "POST",
        "/auth/step-up",
        Some(&c.owner1_token),
        Some(r#"{"password":"not the password"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Right password: a grant, which the DELETE then carries.
    let grant = expect(
        s,
        "POST",
        "/auth/step-up",
        &c.owner1_token,
        Some(&json!({ "password": PASSWORD }).to_string()),
        StatusCode::OK,
    )
    .await;
    let grant_token = grant["grant"].as_str().expect("grant token").to_owned();
    let (status, body) = call_headers(
        s,
        "DELETE",
        &format!("/projects/{probe}"),
        Some(&c.owner1_token),
        None,
        &[("x-oxploy-step-up", &grant_token)],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "grant lets the delete through: {body}");
    let (status, _) =
        call(s, "GET", &format!("/projects/{probe}"), Some(&c.platform_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the project is actually deleted");
}

/// IAM-036: the CLI browser-approval flow end to end on the wire: start,
/// poll pending, approve from a signed-in session, poll collects the key
/// exactly once, and a denied request reaches the poller as denied.
#[tokio::test]
async fn cli_login_start_poll_approve_collect_once() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    let start = expect_anon(
        s,
        "POST",
        "/auth/cli/start",
        Some(r#"{"device_name":"verify-laptop","scopes":["read"]}"#),
        StatusCode::OK,
    )
    .await;
    let device_code = start["device_code"].as_str().unwrap().to_owned();
    let user_code = start["user_code"].as_str().unwrap().to_owned();
    assert!(start["verification_url"].as_str().unwrap().contains("cli-login"), "{start}");

    let poll_body = json!({ "device_code": device_code }).to_string();
    let pending = expect_anon(s, "POST", "/auth/cli/poll", Some(&poll_body), StatusCode::OK).await;
    assert_eq!(pending["status"], "pending", "{pending}");

    // The approval page reads what asks, then the signed-in browser approves.
    let shown = expect(
        s,
        "GET",
        &format!("/auth/cli/request?user_code={user_code}"),
        &c.owner1_token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(shown["device_name"], "verify-laptop", "{shown}");

    let approve_body = json!({ "user_code": user_code }).to_string();
    expect(s, "POST", "/auth/cli/approve", &c.owner1_token, Some(&approve_body), StatusCode::OK)
        .await;

    let approved = expect_anon(s, "POST", "/auth/cli/poll", Some(&poll_body), StatusCode::OK).await;
    assert_eq!(approved["status"], "approved", "{approved}");
    let raw_key = approved["key"].as_str().expect("key handed over once").to_owned();
    expect(s, "GET", "/projects", &format!("Bearer {raw_key}"), None, StatusCode::OK).await;

    // A second poll collects nothing: the hand-over consumed the request.
    let (status, body) = call(s, "POST", "/auth/cli/poll", None, Some(&poll_body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "second poll: {body}");

    // Deny path: a fresh request denied by the browser reads denied.
    let start2 = expect_anon(
        s,
        "POST",
        "/auth/cli/start",
        Some(r#"{"device_name":"verify-phone"}"#),
        StatusCode::OK,
    )
    .await;
    let device2 = start2["device_code"].as_str().unwrap().to_owned();
    let user2 = start2["user_code"].as_str().unwrap().to_owned();
    expect(
        s,
        "POST",
        "/auth/cli/deny",
        &c.owner1_token,
        Some(&json!({ "user_code": user2 }).to_string()),
        StatusCode::OK,
    )
    .await;
    // A denied request answers the poller with a refusal, not a key.
    let (status, body) = call(
        s,
        "POST",
        "/auth/cli/poll",
        None,
        Some(&json!({ "device_code": device2 }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "denied poll: {body}");
}
