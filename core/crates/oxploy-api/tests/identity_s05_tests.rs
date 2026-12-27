#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::http::StatusCode;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The fake provider's answers, swapped per case.
#[derive(Clone, Default)]
struct Fake {
    userinfo: Arc<Mutex<Value>>,
    emails: Arc<Mutex<Value>>,
}

async fn start_fake() -> (String, Fake) {
    let fake = Fake::default();
    let userinfo = fake.userinfo.clone();
    let emails = fake.emails.clone();
    let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let userinfo = userinfo.clone();
        let emails = emails.clone();
        async move {
            let path = req.uri().path().to_owned();
            let method = req.method().clone();
            let payload = if path.contains("emails") {
                emails.lock().unwrap().clone()
            } else if method == axum::http::Method::POST {
                json!({ "access_token": "fake-access-token", "token_type": "bearer" })
            } else {
                userinfo.lock().unwrap().clone()
            };
            axum::Json(payload)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), fake)
}

async fn configure(s: &AppState, platform: &str, provider: &str, base: &str) {
    let mut body = json!({
        "enabled": true,
        "client_id": "fake-client",
        "client_secret": "fake-secret-value-123",
        "base_url": base,
    });
    if provider == "azure" {
        body["tenant"] = json!("common");
    }
    expect(
        s,
        "PUT",
        &format!("/settings/oauth/{provider}"),
        platform,
        Some(&body.to_string()),
        StatusCode::OK,
    )
    .await;
}

/// Drive authorize -> callback for one provider; returns the callback status.
async fn callback_flow(s: &AppState, provider: &str) -> (StatusCode, Value) {
    let authorize = axum::http::Request::builder()
        .uri(format!("/auth/oauth/{provider}"))
        .header("x-forwarded-for", "127.0.0.1")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(router(s), authorize).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "authorize {provider}");
    let flow = response.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap();
    let flow = flow.to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    let authorize: Value = serde_json::from_slice(&bytes).unwrap();
    let url = authorize["redirect_url"].as_str().expect("redirect url").to_owned();
    let state = url
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("state=")))
        .expect("state in authorize url")
        .to_owned();
    let callback = axum::http::Request::builder()
        .uri(format!("/auth/oauth/{provider}/callback?code=fake-code&state={state}"))
        .header("x-forwarded-for", "127.0.0.1")
        .header("cookie", flow)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(router(s), callback).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

// ------------------------------------------------------------------ P14.S05

/// IAM-015: every one of the ten providers signs in against a fake endpoint,
/// settings are stored encrypted, and public listing shows enabled ones.
#[tokio::test]
async fn oauth_all_ten_providers_sign_in_against_fake() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let (base, fake) = start_fake().await;

    // (provider, userinfo, emails payload)
    let cases: Vec<(&str, Value, Value)> = vec![
        (
            "github",
            json!({ "id": 7101, "login": "ghuser" }),
            json!([{ "email": "github@p14.test", "primary": true, "verified": true }]),
        ),
        (
            "google",
            json!({ "sub": "g-7102", "email": "google@p14.test", "email_verified": true }),
            json!(null),
        ),
        (
            "azure",
            json!({ "id": "a-7103", "mail": "azure@p14.test", "userPrincipalName": "azure@p14.test" }),
            json!(null),
        ),
        (
            "authentik",
            json!({ "sub": "au-7104", "email": "authentik@p14.test", "email_verified": true }),
            json!(null),
        ),
        (
            "clerk",
            json!({ "sub": "c-7105", "email": "clerk@p14.test", "email_verified": true }),
            json!(null),
        ),
        (
            "zitadel",
            json!({ "sub": "z-7106", "email": "zitadel@p14.test", "email_verified": true }),
            json!(null),
        ),
        (
            "gitlab",
            json!({ "id": 7107, "email": "gitlab@p14.test", "confirmed_at": "2024-01-01T00:00:00Z" }),
            json!(null),
        ),
        (
            "bitbucket",
            json!({ "uuid": "{bb-7108}", "display_name": "BB" }),
            json!({ "values": [{ "email": "bitbucket@p14.test", "is_primary": true, "is_confirmed": true }] }),
        ),
        (
            "discord",
            json!({ "id": "d-7109", "email": "discord@p14.test", "verified": true }),
            json!(null),
        ),
        (
            "infomaniak",
            json!({ "sub": "i-7110", "email": "infomaniak@p14.test", "email_verified": true }),
            json!(null),
        ),
    ];

    for (provider, userinfo, emails) in cases {
        *fake.userinfo.lock().unwrap() = userinfo;
        *fake.emails.lock().unwrap() = emails;
        configure(s, &c.platform_token, provider, &base).await;
        let (status, body) = callback_flow(s, provider).await;
        assert_eq!(status, StatusCode::OK, "{provider} callback: {body}");
        assert_eq!(body["provider"], provider, "{provider}: {body}");
    }

    // Settings are encrypted at rest: no plaintext secret in the row.
    let row = oxploy_infra::db::entities::oauth_provider_setting::Entity::find()
        .filter(oxploy_infra::db::entities::oauth_provider_setting::Column::Provider.eq("google"))
        .one(&s.db)
        .await
        .unwrap()
        .expect("google settings row");
    assert!(row.config_encrypted.starts_with("enc:"), "encrypted at rest");
    assert!(!row.config_encrypted.contains("fake-secret-value-123"), "no plaintext secret");

    // The public list shows the enabled providers.
    let public =
        expect(s, "GET", "/auth/oauth/providers", &c.platform_token, None, StatusCode::OK).await;
    let ids: Vec<&str> =
        public.as_array().unwrap().iter().filter_map(|p| p["provider"].as_str()).collect();
    assert!(ids.contains(&"google") && ids.contains(&"github"), "public providers: {public}");
}

/// IAM-015: an unverified provider email never links to (or signs in as) an
/// existing account.
#[tokio::test]
async fn oauth_unverified_email_does_not_link_to_existing_account() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let (base, fake) = start_fake().await;

    // The victim already has a password account.
    add_credentials(&s.db, &c.member1_id, PASSWORD).await;

    // Google says the victim's address but email_verified=false.
    *fake.userinfo.lock().unwrap() =
        json!({ "sub": "g-evil", "email": "member1@p14.test", "email_verified": false });
    configure(s, &c.platform_token, "google", &base).await;
    let (status, body) = callback_flow(s, "google").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "unverified google email: {body}");

    // GitHub: primary address exists but is not verified.
    *fake.userinfo.lock().unwrap() = json!({ "id": 7999, "login": "evil" });
    *fake.emails.lock().unwrap() =
        json!([{ "email": "member1@p14.test", "primary": true, "verified": false }]);
    configure(s, &c.platform_token, "github", &base).await;
    let (status, body) = callback_flow(s, "github").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "unverified github email: {body}");

    // No provider identity was linked to the victim.
    let links = oxploy_infra::db::entities::account::Entity::find()
        .filter(oxploy_infra::db::entities::account::Column::UserId.eq(&c.member1_id))
        .all(&s.db)
        .await
        .unwrap();
    assert!(
        links.iter().all(|a| a.provider_id == "credentials"),
        "only the credentials account may exist: {links:?}"
    );
}
