#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use serde_json::json;

// ------------------------------------------------------------------ P14.S10

/// IAM-032/033: every organization has an everyone group; a group capability
/// (here `server.attach`, which nobody holds by default) opens the guarded
/// action, and removing the member closes it on the very next request.
#[tokio::test]
async fn rbac_matrix_groups_capabilities_and_removal_effect() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // The migration/service seeds an everyone group per organization.
    let groups = expect(
        s,
        "GET",
        &format!("/organizations/{}/groups", c.org1),
        &c.owner1_token,
        None,
        StatusCode::OK,
    )
    .await;
    let everyone = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["is_everyone"] == true)
        .expect("everyone group exists");
    let caps: Vec<&str> =
        everyone["capabilities"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(caps.contains(&"application.logs"), "everyone seeds logs: {caps:?}");
    assert!(!caps.contains(&"server.terminal"), "everyone has no terminal: {caps:?}");

    // The capability matrix endpoint names the valid pairs.
    let matrix = expect(s, "GET", "/capabilities", &c.owner1_token, None, StatusCode::OK).await;
    let text = matrix.to_string();
    assert!(
        text.contains("logs") && text.contains("terminal") && text.contains("attach"),
        "{text}"
    );

    // Without `server.attach`, pointing an application at a server is 403.
    let create_body = json!({
        "name": "attach-probe",
        "project_id": c.p1,
        "environment_id": c.e2,
        "server_id": "srv-does-not-exist"
    })
    .to_string();
    let (status, body) =
        call(s, "POST", "/applications", Some(&c.member_token), Some(&create_body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "attach without the capability: {body}");
    assert!(body.to_string().contains("capability"), "{body}");

    // Grant it through a group the owner creates; the next request passes the
    // capability gate (and then fails later on the unknown server, not 403).
    let group_body = json!({ "name": "deployers", "capabilities": ["server.attach"] }).to_string();
    let group = expect(
        s,
        "POST",
        &format!("/organizations/{}/groups", c.org1),
        &c.owner1_token,
        Some(&group_body),
        StatusCode::CREATED,
    )
    .await;
    let group_id = group["id"].as_str().unwrap().to_owned();
    let add_body = json!({ "user_ids": [c.member1_id.as_str()] }).to_string();
    expect(
        s,
        "POST",
        &format!("/organizations/{}/groups/{group_id}/members", c.org1),
        &c.owner1_token,
        Some(&add_body),
        StatusCode::OK,
    )
    .await;
    let (status, body) =
        call(s, "POST", "/applications", Some(&c.member_token), Some(&create_body)).await;
    assert_ne!(status, StatusCode::FORBIDDEN, "capability granted must open the gate: {body}");
    assert!(!body.to_string().contains("capability required"), "{body}");

    // Removing the member takes effect on the next request.
    expect(
        s,
        "DELETE",
        &format!("/organizations/{}/groups/{group_id}/members/{}", c.org1, c.member1_id),
        &c.owner1_token,
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    let (status, body) =
        call(s, "POST", "/applications", Some(&c.member_token), Some(&create_body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "removal must hold immediately: {body}");
}

/// IAM-034: a service user holds only its groups' grants, its API key works
/// for those, and it cannot sign in with a password.
#[tokio::test]
async fn rbac_matrix_service_user_key_works_and_login_refused() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // A group granting project read.
    let group_body = json!({ "name": "readers", "permissions": ["project:read"] }).to_string();
    let group = expect(
        s,
        "POST",
        &format!("/organizations/{}/groups", c.org1),
        &c.owner1_token,
        Some(&group_body),
        StatusCode::CREATED,
    )
    .await;
    let group_id = group["id"].as_str().unwrap().to_owned();

    let su_body = json!({ "name": "ci-bot", "group_ids": [group_id] }).to_string();
    let su = expect(
        s,
        "POST",
        &format!("/organizations/{}/service-users", c.org1),
        &c.owner1_token,
        Some(&su_body),
        StatusCode::CREATED,
    )
    .await;
    let su_id = su["id"].as_str().expect("service user id").to_owned();
    let su_email = su["email"].as_str().expect("service user email").to_owned();

    // Its key works for what the group grants.
    let key_body = json!({ "name": "ci", "scopes": ["read"] }).to_string();
    let key = expect(
        s,
        "POST",
        &format!("/organizations/{}/service-users/{su_id}/api-keys", c.org1),
        &c.owner1_token,
        Some(&key_body),
        StatusCode::CREATED,
    )
    .await;
    let raw = key["key"].as_str().expect("raw key once").to_owned();
    expect(s, "GET", "/projects", &format!("Bearer {raw}"), None, StatusCode::OK).await;

    // It has no password: login with any password is refused.
    let login_body = json!({ "email": su_email, "password": "whatever-pass-123" }).to_string();
    let (status, body) = call(s, "POST", "/auth/login", None, Some(&login_body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "service user login: {body}");

    // And it holds no membership flags: a write the group does not grant is
    // refused even though the key is valid.
    let (status, _) = call(
        s,
        "POST",
        "/projects",
        Some(&format!("Bearer {raw}")),
        Some(&json!({ "name": "nope", "organization_id": c.org1 }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
