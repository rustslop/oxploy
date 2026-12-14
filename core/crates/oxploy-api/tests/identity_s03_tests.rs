#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::json;

// ------------------------------------------------------------------ P14.S03

/// IAM-022: a sole owner cannot delete their account (409 on request and on
/// confirm); after transferring ownership the emailed-code flow deletes the
/// user together with its sessions and API keys.
#[tokio::test]
async fn account_lifecycle_sole_owner_blocked_then_transfer_and_delete() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // The owner owns exactly one organization and nobody else owns it.
    let check =
        expect(s, "GET", "/users/me/delete-account/check", &c.owner1_token, None, StatusCode::OK)
            .await;
    assert_eq!(check["can_delete"], false, "{check}");

    let (status, body) =
        call(s, "POST", "/users/me/delete-account/request", Some(&c.owner1_token), Some("{}"))
            .await;
    // request handler takes no Json body in signature order (State, auth) but
    // serde body {} is ignored by axum without a Json extractor.
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) =
        call(s, "DELETE", "/users/me", Some(&c.owner1_token), Some(r#"{"code":"ABCDEF123456"}"#))
            .await;
    assert_eq!(status, StatusCode::CONFLICT, "sole owner confirm must be refused: {body}");

    // An API key of the owner, to prove deletion removes tokens too.
    let key = expect(
        s,
        "POST",
        "/api-keys",
        &c.owner1_token,
        Some(r#"{"name":"doomed"}"#),
        StatusCode::OK,
    )
    .await;
    let _key_id = key["id"].as_str().unwrap().to_owned();

    // Transfer ownership to the org admin, then the request succeeds and a
    // hashed code row exists.
    let body = json!({ "new_owner_id": c.admin1_id }).to_string();
    expect(
        s,
        "POST",
        &format!("/organizations/{}/transfer-ownership", c.org1),
        &c.owner1_token,
        Some(&body),
        StatusCode::OK,
    )
    .await;
    expect(
        s,
        "POST",
        "/users/me/delete-account/request",
        &c.owner1_token,
        Some("{}"),
        StatusCode::OK,
    )
    .await;
    let identifier = format!("account-delete:{}", c.owner1_id);
    let rows = oxploy_infra::db::entities::verification::Entity::find()
        .filter(oxploy_infra::db::entities::verification::Column::Identifier.eq(&identifier))
        .all(&s.db)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "one code row must be stored");
    assert!(rows[0].value.len() >= 32, "the code must be stored hashed: {}", rows[0].value);

    // Replace it with a known code (the emailed one is random by design) and
    // prove a wrong code is refused before the right one deletes.
    oxploy_infra::db::entities::verification::Entity::delete_many()
        .filter(oxploy_infra::db::entities::verification::Column::Identifier.eq(&identifier))
        .exec(&s.db)
        .await
        .unwrap();
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::verification::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        identifier: Set(identifier),
        value: Set(oxploy_auth::hash_token("ABCDEF123456")),
        expires_at: Set(now + chrono::TimeDelta::try_minutes(15).unwrap()),
        created_at: Set(Some(now)),
        updated_at: Set(Some(now)),
    }
    .insert(&s.db)
    .await
    .unwrap();

    let (status, body) =
        call(s, "DELETE", "/users/me", Some(&c.owner1_token), Some(r#"{"code":"000000000000"}"#))
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "wrong code: {body}");

    let (status, body) =
        call(s, "DELETE", "/users/me", Some(&c.owner1_token), Some(r#"{"code":"ABCDEF123456"}"#))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // User, sessions and API keys are gone.
    let gone = oxploy_infra::db::entities::user::Entity::find_by_id(&c.owner1_id)
        .one(&s.db)
        .await
        .unwrap();
    assert!(gone.is_none(), "the user row must be deleted");
    let sessions = oxploy_infra::db::entities::session::Entity::find()
        .filter(oxploy_infra::db::entities::session::Column::UserId.eq(&c.owner1_id))
        .all(&s.db)
        .await
        .unwrap();
    assert!(sessions.is_empty(), "sessions must be deleted");
    let keys = oxploy_infra::db::entities::api_key::Entity::find()
        .filter(oxploy_infra::db::entities::api_key::Column::ReferenceId.eq(&c.owner1_id))
        .all(&s.db)
        .await
        .unwrap();
    assert!(keys.is_empty(), "api keys must be deleted");
}

/// IAM-026: with registration off, public signup answers 403 while an
/// invitation still registers and an admin can create a user with
/// credentials.
#[tokio::test]
async fn account_lifecycle_registration_toggle_invites_and_admin_credentials() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    expect(
        s,
        "PUT",
        "/settings/registration",
        &c.platform_token,
        Some(r#"{"enabled":false}"#),
        StatusCode::OK,
    )
    .await;
    let setting =
        expect(s, "GET", "/settings/registration", &c.platform_token, None, StatusCode::OK).await;
    assert_eq!(setting["is_registration_enabled"], false, "{setting}");

    let (status, body) = call(
        s,
        "POST",
        "/auth/register",
        None,
        Some(r#"{"email":"newbie@p14.test","password":"correct horse battery staple 42"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "disabled registration: {body}");

    // An invitation still works.
    let invite_body = json!({ "email": "invited@p14.test", "role": "member" }).to_string();
    let invite = expect(
        s,
        "POST",
        &format!("/organizations/{}/invitations", c.org1),
        &c.owner1_token,
        Some(&invite_body),
        StatusCode::OK,
    )
    .await;
    let invite_url = invite["invite_url"].as_str().expect("invite url");
    let token = invite_url
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("token=")))
        .expect("invitation token in url")
        .to_owned();
    let register_body =
        json!({ "email": "invited@p14.test", "password": PASSWORD, "invitation_token": token })
            .to_string();
    let (status, body) = call(s, "POST", "/auth/register", None, Some(&register_body)).await;
    assert_eq!(status, StatusCode::OK, "invited registration: {body}");

    // Admin-created credentials work while registration is off; a member may
    // not create users that way.
    let create_body = json!({ "email": "staff@p14.test", "password": PASSWORD }).to_string();
    let (status, body) =
        call(s, "POST", "/users/with-credentials", Some(&c.platform_token), Some(&create_body))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) =
        call(s, "POST", "/users/with-credentials", Some(&c.member_token), Some(&create_body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// UI-043: the Accept Invitation page reads and answers an invitation by
/// its token alone — `GET /invitations/{token}` names the invited email,
/// and accepting it for the account that already exists under that email
/// makes the membership; a spent token is refused.
#[tokio::test]
async fn invitation_token_routes_read_and_accept() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    let created = expect(
        s,
        "POST",
        "/users/with-credentials",
        &c.platform_token,
        Some(&json!({ "email": "token-invitee@p14.test", "password": PASSWORD }).to_string()),
        StatusCode::OK,
    )
    .await;
    let user_id = created["id"].as_str().expect("created user id").to_owned();

    let invite = expect(
        s,
        "POST",
        &format!("/organizations/{}/invitations", c.org1),
        &c.owner1_token,
        Some(&json!({ "email": "token-invitee@p14.test", "role": "member" }).to_string()),
        StatusCode::OK,
    )
    .await;
    let invite_url = invite["invite_url"].as_str().expect("invite url");
    let token = invite_url
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("token=")))
        .expect("invitation token in url")
        .to_owned();

    let (status, body) = call(s, "GET", &format!("/invitations/{token}"), None, None).await;
    assert_eq!(status, StatusCode::OK, "invitation by token: {body}");
    assert_eq!(body["email"], "token-invitee@p14.test", "{body}");
    assert_eq!(body["status"], "pending", "{body}");
    assert!(
        body["invited_by"].as_str().is_some_and(|by| !by.is_empty()),
        "invited_by named: {body}"
    );

    let (status, body) =
        call(s, "POST", &format!("/invitations/{token}/accept"), None, Some("{}")).await;
    assert_eq!(status, StatusCode::OK, "accept by token: {body}");
    assert_eq!(body["ok"], true, "{body}");

    let members = expect(
        s,
        "GET",
        &format!("/organizations/{}/members", c.org1),
        &c.owner1_token,
        None,
        StatusCode::OK,
    )
    .await;
    assert!(members.to_string().contains(&user_id), "the accepted invitee is a member: {members}");

    let (status, _) =
        call(s, "POST", &format!("/invitations/{token}/accept"), None, Some("{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a spent token is refused");

    // Decline spends a fresh invitation without making a membership.
    let second = expect(
        s,
        "POST",
        &format!("/organizations/{}/invitations", c.org1),
        &c.owner1_token,
        Some(&json!({ "email": "token-decliner@p14.test", "role": "member" }).to_string()),
        StatusCode::OK,
    )
    .await;
    let second_url = second["invite_url"].as_str().expect("second invite url");
    let second_token = second_url
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("token=")))
        .expect("second invitation token in url")
        .to_owned();
    let (status, body) =
        call(s, "POST", &format!("/invitations/{second_token}/decline"), None, Some("{}")).await;
    assert_eq!(status, StatusCode::OK, "decline by token: {body}");
    let (status, _) = call(s, "GET", &format!("/invitations/{second_token}"), None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a declined token no longer reads");
}
/// IAM-027: a forced password reset blocks every non-exempt route with 403
/// until the password is changed; changing it (even to the same value is
/// refused) clears the block.
#[tokio::test]
async fn account_lifecycle_force_password_reset_blocks_until_changed() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    add_credentials(&s.db, &c.member1_id, PASSWORD).await;

    expect(
        s,
        "POST",
        &format!("/admin/users/{}/force-password-reset", c.member1_id),
        &c.platform_token,
        Some("{}"),
        StatusCode::OK,
    )
    .await;

    // The force endpoint revoked the old session; a fresh sign-in session is
    // blocked everywhere except the password change.
    add_session(&s.db, &c.member1_id, "member1-reset-token").await;
    let (status, body) = call(s, "GET", "/projects", Some("member1-reset-token"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("password reset"), "{body}");

    let (status, body) = call(
        s,
        "POST",
        "/auth/force-password-reset",
        Some("member1-reset-token"),
        Some(&json!({ "current_password": PASSWORD, "new_password": PASSWORD }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "same password must be refused: {body}");

    let (status, body) = call(
        s,
        "POST",
        "/auth/force-password-reset",
        Some("member1-reset-token"),
        Some(
            &json!({ "current_password": PASSWORD, "new_password": "a brand new password 99" })
                .to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = call(s, "GET", "/projects", Some("member1-reset-token"), None).await;
    assert_eq!(status, StatusCode::OK, "after the change the block is gone: {body}");
}

/// IAM-030: organization deletion previews every resource, requires the
/// typed name, and then removes the organization and its projects.
#[tokio::test]
async fn account_lifecycle_organization_delete_preview_and_typed_confirm() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    let preview = expect(
        s,
        "GET",
        &format!("/organizations/{}/delete-preview", c.org1),
        &c.owner1_token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["confirmation_text"], "Org One", "{preview}");
    assert!(preview["total_resources"].as_u64().unwrap_or(0) > 0, "{preview}");
    assert!(
        preview["resources"]["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"].as_str() == Some(c.p1.as_str())),
        "{preview}"
    );

    let (status, body) = call(
        s,
        "DELETE",
        &format!("/organizations/{}", c.org1),
        Some(&c.owner1_token),
        Some(r#"{"confirm_name":"wrong name"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "typed confirm is required: {body}");

    let (status, _) =
        call(s, "GET", &format!("/organizations/{}", c.org1), Some(&c.platform_token), None).await;
    assert_eq!(status, StatusCode::OK, "a refused delete removes nothing");

    expect(
        s,
        "DELETE",
        &format!("/organizations/{}", c.org1),
        &c.owner1_token,
        Some(r#"{"confirm_name":"Org One"}"#),
        StatusCode::OK,
    )
    .await;
    let (status, _) =
        call(s, "GET", &format!("/organizations/{}", c.org1), Some(&c.platform_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) =
        call(s, "GET", &format!("/projects/{}", c.p1), Some(&c.platform_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "its projects are purged with it");
}
