#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use serde_json::json;

/// Insert a scoped API key row directly and return the raw key.
async fn insert_scoped_key(
    db: &sea_orm::DatabaseConnection,
    reference_id: &str,
    scopes: &[&str],
) -> String {
    let now = chrono::Utc::now().naive_utc();
    let raw = oxploy_auth::api_key::generate_api_key("oxploy").unwrap();
    let key_body = raw.strip_prefix("oxploy_").unwrap();
    oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        name: Set(Some(format!("inserted-{}", scopes.join(",")))),
        start: Set(Some(raw[..16].to_owned())),
        prefix: Set(Some(key_body[..8].to_owned())),
        key: Set(oxploy_auth::api_key::hash_api_key(&raw)),
        config_id: Set("default".to_owned()),
        reference_id: Set(reference_id.to_owned()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(Some(0)),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
        scopes: Set(Some(json!(scopes))),
        legacy_root_warning: Set(false),
        limit_projects: Set(None),
        limit_services: Set(None),
        expiration_warning_sent_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    raw
}

/// Create an API key for `owner_token` and return its raw key and id.
async fn make_key(
    s: &AppState,
    owner_token: &str,
    scopes: &[&str],
    expires_in_days: Option<i32>,
) -> (String, String) {
    let mut body = json!({ "name": "verify", "scopes": scopes });
    if let Some(days) = expires_in_days {
        body["expires_in_days"] = json!(days);
    }
    let value =
        expect(s, "POST", "/api-keys", owner_token, Some(&body.to_string()), StatusCode::OK).await;
    (
        value["key"].as_str().expect("raw key shown once").to_owned(),
        value["id"].as_str().expect("key id").to_owned(),
    )
}

// ------------------------------------------------------------------ P14.S04

/// IAM-012: a `read` token gets 403 on writes (method guard), a `deploy`
/// token can deploy but cannot read env values, secrets are masked without
/// `read:sensitive`, and a token never exceeds its owner's rights.
#[tokio::test]
async fn token_scopes_read_deploy_masking_and_owner_ceiling() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // A secret env var on the p1/e1 application.
    expect(
        s,
        "POST",
        &format!("/applications/{}/env-vars", c.app_p1_e1),
        &c.owner1_token,
        Some(r#"{"key":"API_SECRET","value":"s3cr3t-value-123"}"#),
        StatusCode::CREATED,
    )
    .await;

    // read token: reads pass, writes 403.
    let (read_key, _) = make_key(s, &c.owner1_token, &["read"], None).await;
    let read_bearer = format!("Bearer {read_key}");
    expect(s, "GET", "/projects", &read_bearer, None, StatusCode::OK).await;
    let (status, body) = call(
        s,
        "POST",
        "/projects",
        Some(&read_bearer),
        Some(r#"{"name":"nope","organization_id":"x"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "read token on a write: {body}");

    // Masking: the read token sees the variable masked, never the value.
    let (status, body) = call(
        s,
        "GET",
        &format!("/applications/{}/env-vars", c.app_p1_e1),
        Some(&read_bearer),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let text = body.to_string();
    assert!(text.contains("API_SECRET"), "the name is visible: {text}");
    assert!(!text.contains("s3cr3t-value-123"), "the value must be masked: {text}");

    // read:sensitive sees the value.
    let (sensitive_key, _) = make_key(s, &c.owner1_token, &["read:sensitive"], None).await;
    let (status, body) = call(
        s,
        "GET",
        &format!("/applications/{}/env-vars", c.app_p1_e1),
        Some(&format!("Bearer {sensitive_key}")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("s3cr3t-value-123"), "sensitive read unmasks: {body}");

    // deploy token: deploys (202), but env reads are 403.
    let (deploy_key, _) = make_key(s, &c.owner1_token, &["deploy"], None).await;
    let deploy_bearer = format!("Bearer {deploy_key}");
    let (status, body) = call(
        s,
        "POST",
        &format!("/applications/{}/deploy", c.app_p1_e1),
        Some(&deploy_bearer),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "deploy token deploys: {body}");
    let (status, body) = call(
        s,
        "GET",
        &format!("/applications/{}/env-vars", c.app_p1_e1),
        Some(&deploy_bearer),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "deploy token must not read env: {body}");
    let (status, _) = call(
        s,
        "POST",
        "/projects",
        Some(&deploy_bearer),
        Some(r#"{"name":"nope","organization_id":"x"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "deploy token must not create projects");

    // Owner ceiling: a member's root token still cannot do what the member
    // cannot (admin settings), and cannot create projects (no such grant).
    // Inserted directly: a plain member may not mint keys through the API
    // (`can_access_to_api` is off), which is itself part of the ceiling.
    let member_raw = insert_scoped_key(&s.db, &c.member1_id, &["root"]).await;
    let member_bearer = format!("Bearer {member_raw}");
    let (status, _) = call(s, "GET", "/settings/registration", Some(&member_bearer), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a token never exceeds its owner");
    let (status, _) = call(
        s,
        "POST",
        "/projects",
        Some(&member_bearer),
        Some(&json!({ "name": "sneaky", "organization_id": c.org1 }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "member root token still lacks Create Project");

    // Legacy keys (no scopes column) read as root with the warning shown.
    let now = chrono::Utc::now().naive_utc();
    let legacy_id = ulid::Ulid::new().to_string();
    let raw = oxploy_auth::api_key::generate_api_key("oxploy").unwrap();
    let key_body = raw.strip_prefix("oxploy_").unwrap();
    oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(legacy_id.clone()),
        name: Set(Some("legacy".to_owned())),
        start: Set(Some(raw[..16].to_owned())),
        prefix: Set(Some(key_body[..8].to_owned())),
        key: Set(oxploy_auth::api_key::hash_api_key(&raw)),
        config_id: Set("default".to_owned()),
        reference_id: Set(c.owner1_id.clone()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(Some(0)),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
        scopes: Set(None),
        legacy_root_warning: Set(true),
        limit_projects: Set(None),
        limit_services: Set(None),
        expiration_warning_sent_at: Set(None),
    }
    .insert(&s.db)
    .await
    .unwrap();
    let list = expect(s, "GET", "/api-keys", &c.owner1_token, None, StatusCode::OK).await;
    let legacy = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"].as_str() == Some(legacy_id.as_str()))
        .expect("legacy key listed");
    assert_eq!(legacy["scopes"], json!(["root"]), "{legacy}");
    assert!(
        legacy["warning"].as_str().is_some_and(|w| w.contains("root")),
        "the legacy warning must be shown: {legacy}"
    );
    expect(s, "GET", "/projects", &format!("Bearer {raw}"), None, StatusCode::OK).await;
}

/// IAM-013: the expiry sweep warns once inside the window and never twice,
/// claiming the warning atomically.
#[tokio::test]
async fn token_scopes_expiry_warning_fires_once() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // Long-lived key (30 days) expiring in 3 days: inside the 7-day window.
    let (_key, id) = make_key(s, &c.owner1_token, &["read"], Some(30)).await;
    let soon = chrono::Utc::now().naive_utc() + chrono::TimeDelta::try_days(3).unwrap();
    let mut row: oxploy_infra::db::entities::api_key::ActiveModel =
        oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
            .one(&s.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    row.expires_at = Set(Some(soon));
    // A 30-day token: created 27 days ago, expiring in 3 (inside the
    // 7-day warning window for long-lived tokens).
    row.created_at = Set(chrono::Utc::now().naive_utc() - chrono::TimeDelta::try_days(27).unwrap());
    row.update(&s.db).await.unwrap();

    let first =
        expect(s, "POST", "/api-keys/check-expiry", &c.platform_token, Some("{}"), StatusCode::OK)
            .await;
    assert!(first["warned"].as_u64().unwrap_or(0) >= 1, "first sweep warns: {first}");

    let claimed = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&s.db)
        .await
        .unwrap()
        .unwrap();
    assert!(claimed.expiration_warning_sent_at.is_some(), "the warning is claimed");

    let second =
        expect(s, "POST", "/api-keys/check-expiry", &c.platform_token, Some("{}"), StatusCode::OK)
            .await;
    assert_eq!(second["warned"], 0, "second sweep must not warn again: {second}");
}

/// IAM-029: the IP allow-list refuses API tokens from other addresses
/// (fail-closed), and clearing it (the CLI recovery path's DB effect)
/// restores access.
#[tokio::test]
async fn token_scopes_ip_allowlist_denies_and_cli_clear_recovers() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let (key, _) = make_key(s, &c.owner1_token, &["read"], None).await;
    let bearer = format!("Bearer {key}");

    expect(s, "GET", "/projects", &bearer, None, StatusCode::OK).await;

    expect(
        s,
        "PUT",
        "/settings/api-ip-allowlist",
        &c.platform_token,
        Some(r#"{"allowed_ips":["203.0.113.7"]}"#),
        StatusCode::OK,
    )
    .await;
    // Sessions are not API tokens: the owner session still works.
    expect(s, "GET", "/projects", &c.owner1_token, None, StatusCode::OK).await;
    let (status, body) = call(s, "GET", "/projects", Some(&bearer), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "token from a refused address: {body}");

    // The recovery path: `oxploy clear-api-ip-allowlist` clears the stored
    // list in the database; the same service call is exercised here because
    // the CLI binary is proven against a real database in P14.S11's E2E.
    oxploy_infra::db::services::core::clear_api_ip_allowlist(&s.db).await.unwrap();
    expect(s, "GET", "/projects", &bearer, None, StatusCode::OK).await;
}
