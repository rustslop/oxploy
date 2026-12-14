#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

const SCIM_TOKEN: &str = "s07-scim-token";

async fn scim_setup() -> Cast {
    let c = cast().await;
    oxploy_infra::db::entities::scim_provider::ActiveModel {
        id: Set("s07-provider".to_owned()),
        provider_id: Set("okta".to_owned()),
        scim_token: Set(oxploy_auth::hash_session_token(SCIM_TOKEN)),
        organization_id: Set(Some(c.org1.clone())),
    }
    .insert(&c.state.db)
    .await
    .unwrap();
    c
}

async fn scim_call(
    s: &AppState,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, Value) {
    let app = routers::build_api_v1_no_rate_limit(s).with_state(s.clone());
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {SCIM_TOKEN}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Body::from(body.unwrap_or_default().to_owned())).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn group_named(s: &AppState, display: &str) -> Value {
    let (status, body) = scim_call(s, "GET", "/scim/v2/Groups", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["Resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["displayName"] == json!(display))
        .cloned()
        .expect("role group")
}

// ------------------------------------------------------------------ P14.S07

/// IAM-020 leftovers: `PUT /Users/{id}` replaces `active` (disable, then
/// re-enable) and refuses to rename `userName`.
#[tokio::test]
async fn scim_put_user_replaces_active() {
    if skip_without_database().await {
        return;
    }
    let c = scim_setup().await;
    let s = &c.state;

    let (status, created) =
        scim_call(s, "POST", "/scim/v2/Users", Some(r#"{"userName":"put@p14.test"}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();

    let (status, body) = scim_call(
        s,
        "PUT",
        &format!("/scim/v2/Users/{id}"),
        Some(r#"{"userName":"put@p14.test","active":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], true, "{body}");

    let (status, body) = scim_call(
        s,
        "PUT",
        &format!("/scim/v2/Users/{id}"),
        Some(r#"{"userName":"put@p14.test","active":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], false, "{body}");
    // Disabled is inactive, not deleted: the resource still reads back.
    let (status, got) = scim_call(s, "GET", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["active"], false, "{got}");

    let (status, body) = scim_call(
        s,
        "PUT",
        &format!("/scim/v2/Users/{id}"),
        Some(r#"{"userName":"put@p14.test","active":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "re-enable: {body}");
    assert_eq!(body["active"], true, "{body}");

    let (status, _) = scim_call(
        s,
        "PUT",
        &format!("/scim/v2/Users/{id}"),
        Some(r#"{"userName":"renamed@p14.test","active":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "userName cannot be renamed");

    let (status, _) = scim_call(
        s,
        "PUT",
        "/scim/v2/Users/no-such-user",
        Some(r#"{"userName":"x@p14.test","active":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// IAM-020 (RFC 7644 §3.6): after DELETE the user answers 404 everywhere —
/// repeated DELETE, list, and groups — and creating the `userName` again
/// reactivates it as a plain member.
#[tokio::test]
async fn scim_deprovision_reads_and_reactivation() {
    if skip_without_database().await {
        return;
    }
    let c = scim_setup().await;
    let s = &c.state;

    let (status, created) =
        scim_call(s, "POST", "/scim/v2/Users", Some(r#"{"userName":"gone@p14.test"}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();

    // Make it an admin-role member directly, so reactivation proving "plain
    // member" is meaningful.
    let mut member: oxploy_infra::db::entities::member::ActiveModel =
        oxploy_infra::db::entities::member::Entity::find()
            .filter(oxploy_infra::db::entities::member::Column::UserId.eq(&id))
            .one(&s.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    member.role = Set("admin".to_owned());
    member.update(&s.db).await.unwrap();

    let admin_before = group_named(&c.state, "admin").await;
    assert!(
        admin_before["members"].as_array().unwrap().iter().any(|m| m["value"] == json!(id)),
        "admin group holds the user before: {admin_before}"
    );

    let (status, _) = scim_call(s, "DELETE", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = scim_call(s, "DELETE", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "repeated DELETE is 404");
    let (status, _) = scim_call(s, "GET", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let filter = "filter=userName%20eq%20%22gone%40p14.test%22";
    let (status, list) = scim_call(s, "GET", &format!("/scim/v2/Users?{filter}"), None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["totalResults"], 0, "deprovisioned user leaves the list: {list}");

    let admin_after = group_named(&c.state, "admin").await;
    assert!(
        !admin_after["members"].as_array().unwrap().iter().any(|m| m["value"] == json!(id)),
        "deprovisioned user leaves its groups: {admin_after}"
    );

    // Re-create the same userName: reactivates as a plain member.
    let (status, recreated) =
        scim_call(s, "POST", "/scim/v2/Users", Some(r#"{"userName":"gone@p14.test"}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{recreated}");
    assert_eq!(recreated["id"], id, "same account reactivates: {recreated}");
    assert_eq!(recreated["active"], true, "{recreated}");

    let row = oxploy_infra::db::services::auth::find_user_by_id(&s.db, &id).await.unwrap().unwrap();
    assert_ne!(row.banned, Some(true), "the ban is cleared on reactivation");
    let member_row = oxploy_infra::db::entities::member::Entity::find()
        .filter(oxploy_infra::db::entities::member::Column::UserId.eq(&id))
        .filter(oxploy_infra::db::entities::member::Column::OrganizationId.eq(&c.org1))
        .one(&s.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(member_row.role, "member", "reactivated as a plain member");
}
