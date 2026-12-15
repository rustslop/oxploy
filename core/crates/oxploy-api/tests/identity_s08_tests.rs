#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::json;

// ------------------------------------------------------------------ P14.S08

/// IAM-021 (wire half; the browser half is admin/e2e/passkeys.spec.ts):
/// the instance toggle gates registration, the public status reads it, the
/// last sign-in method cannot be removed, and removing a passkey of an
/// account that still has a password works.
#[tokio::test]
async fn passkeys_toggle_and_last_method_guard() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    // Default (no settings row) is enabled; the public status says so.
    let status_body =
        expect(s, "GET", "/auth/passkey/status", &c.platform_token, None, StatusCode::OK).await;
    assert_eq!(status_body["enabled"], true, "{status_body}");

    // Turn it off: registration start is refused.
    expect(
        s,
        "PUT",
        "/settings/passkeys",
        &c.platform_token,
        Some(r#"{"enabled":false}"#),
        StatusCode::OK,
    )
    .await;
    let (status, _) =
        call(s, "POST", "/auth/passkey/register/start", Some(&c.owner1_token), Some("{}")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "register/start while disabled");

    // Back on for the rest.
    expect(
        s,
        "PUT",
        "/settings/passkeys",
        &c.platform_token,
        Some(r#"{"enabled":true}"#),
        StatusCode::OK,
    )
    .await;

    // A passkey-only user (no password, no linked provider): its only
    // passkey cannot be removed.
    let passonly_id = ulid::Ulid::new().to_string();
    add_user(&s.db, &passonly_id, "passonly@p14.test", "user").await;
    add_session(&s.db, &passonly_id, "passonly-token").await;
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::passkey::ActiveModel {
        id: Set("passonly-key-1".to_owned()),
        user_id: Set(passonly_id.clone()),
        name: Set(Some("only key".to_owned())),
        public_key: Set("{}".to_owned()),
        credential_id: Set("cred-1".to_owned()),
        counter: Set(0),
        transports: Set(None),
        aaguid: Set(None),
        backed_up: Set(false),
        device_type: Set("multiDevice".to_owned()),
        created_at: Set(Some(now)),
    }
    .insert(&s.db)
    .await
    .unwrap();
    let (status, body) =
        call(s, "DELETE", "/users/me/passkeys/passonly-key-1", Some("passonly-token"), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "last-method removal: {body}");
    assert!(body.to_string().contains("last sign-in method"), "{body}");

    // The same row shape on an account with a password removes fine (the
    // delete guard does not read the credential, and the route works).
    add_credentials(&s.db, &c.member1_id, PASSWORD).await;
    oxploy_infra::db::entities::passkey::ActiveModel {
        id: Set("member-key-1".to_owned()),
        user_id: Set(c.member1_id.clone()),
        name: Set(Some("spare".to_owned())),
        public_key: Set("{}".to_owned()),
        credential_id: Set("cred-1".to_owned()),
        counter: Set(0),
        transports: Set(None),
        aaguid: Set(None),
        backed_up: Set(false),
        device_type: Set("multiDevice".to_owned()),
        created_at: Set(Some(now)),
    }
    .insert(&s.db)
    .await
    .unwrap();
    let (status, body) =
        call(s, "DELETE", "/users/me/passkeys/member-key-1", Some(&c.member_token), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Status endpoint is public.
    let (status, body) = call(s, "GET", "/auth/passkey/status", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let _ = json!(0);
}

/// IAM-021: registration start answers a usable challenge (the browser
/// suite's failure on CI 2026-12-14 was a 500 here, before any credential
/// existed — this pins the happy path on the wire).
#[tokio::test]
async fn passkeys_register_start_returns_a_challenge() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    // The E2E stack serves on a random port; the RP origin carries it.
    let config = oxploy_api::state::AppConfig {
        admin_url: "http://localhost:43525".to_owned(),
        ..Default::default()
    };
    let mut state = AppState::new(c.state.db.clone(), config);
    state.encryption_key = c.state.encryption_key.clone();
    let s = &state;
    let (status, body) =
        call(s, "POST", "/auth/passkey/register/start", Some(&c.owner1_token), Some("{}")).await;
    assert_eq!(status, StatusCode::OK, "register/start: {body}");
    assert!(
        body["challenge_id"].as_str().is_some_and(|v| !v.is_empty()),
        "challenge id issued: {body}"
    );
    assert!(
        body["options"]["publicKey"]["challenge"].is_string()
            || body["options"]["publicKey"]["challenge"].is_array(),
        "creation options carry a challenge: {body}"
    );
}
