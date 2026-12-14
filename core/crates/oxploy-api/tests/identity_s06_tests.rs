#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::json;

const IDP_CERT: &str = r#"-----BEGIN CERTIFICATE-----
MIIDGTCCAgGgAwIBAgIUbZP9px1dl9mAAloFc8i9L5ZskaAwDQYJKoZIhvcNAQEL
BQAwHDEaMBgGA1UEAwwRZmFrZS1pZHAucDE0LnRlc3QwHhcNMjYxMjExMTgwMzE3
WhcNMzYxMjA4MTgwMzE3WjAcMRowGAYDVQQDDBFmYWtlLWlkcC5wMTQudGVzdDCC
ASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBANvCEk0/9d5UIdMhMyEgkdV3
MG0BypE0SKBqVsp3XHiGSMhFkRxEWTQVSdOX2Bs0+3+9EVW99lh6vFLHKatjrg+C
O7mZ/XNnb+imTXcWKh8w7s4vO01E4pozVuNX+1nMI3EMmaBHYO7q5UlXO6ezs31J
OtHqsyQI2evTXh+jlknOw/G1vEocXu/9gJS2JDbw7gBeHPkOzzuGo4rOci+5tJjF
XaZ6fJQANaMYGM15Eh7dr9fMMsSdfVqcFvN5V81DjU7yUhWOaHUGT8e/Aub8LGEN
IfZ7BE+6Qs8qiKDNZ6QstvUFJahnJLNF1rvGJb8H0LJjEIQgZ9PEhSa+Myk71qkC
AwEAAaNTMFEwHQYDVR0OBBYEFAcqXvQ5Ido7v4D5rkHRI7pAGRhxMB8GA1UdIwQY
MBaAFAcqXvQ5Ido7v4D5rkHRI7pAGRhxMA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZI
hvcNAQELBQADggEBAJtkKMgLNujP/SwcLNh4hlrnn0IBBGNPs5bzjRlePSP8O65u
ybVJctIINIpurlsPDVUIvSwge1dYzjBPB3yc6BX5cO+MaLU/C6z9LDRQmHiyMn8k
b+nrsR9ljsOrCp2HyKtoiQGp01JhGoVstDLwzHzw1sP5bTmTGfbpmdxMS8qM+/pa
sSvz6JBVd1y95qj2CLp8TZeP21J/KyAkjxKFd9xN2G1yd/q19anS2lzDoozSXVio
7oBPehU4rmPbPA0KoUOarCWwcJNTQz0+pWHRSw6v176AhcYYQ5FUoSZyF/uGth5I
/F9imrGpc2MIlI7Tlpyjncl3t2m23yUHRHiWYgI=
-----END CERTIFICATE-----"#;
const ISSUER: &str = "https://idp.p14.test/entity";

async fn saml_setup() -> Cast {
    let c = cast().await;
    let config = json!({
        "idp_sso_url": "https://idp.p14.test/sso",
        "idp_certificate": IDP_CERT,
    })
    .to_string();
    oxploy_infra::db::entities::sso_provider::ActiveModel {
        id: Set("s06-provider".to_owned()),
        issuer: Set(ISSUER.to_owned()),
        oidc_config: Set(None),
        saml_config: Set(Some(config)),
        provider_id: Set("fake".to_owned()),
        user_id: Set(None),
        organization_id: Set(None),
        domain: Set("p14.test".to_owned()),
        created_at: Set(chrono::Utc::now().naive_utc()),
    }
    .insert(&c.state.db)
    .await
    .unwrap();
    c
}

/// POST a form body to the ACS endpoint, as an IdP browser post does.
async fn acs_call(
    s: &AppState,
    relay: &str,
    response_b64: &str,
) -> (StatusCode, serde_json::Value) {
    let body = format!("SAMLResponse={response_b64}&RelayState={relay}");
    let app = routers::build_api_v1_no_rate_limit(s).with_state(s.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/sso/fake/acs")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text })))
}

// ------------------------------------------------------------------ P14.S06

/// IAM-017 (wire half): SP metadata publishes, login start stores a pending
/// request, and the ACS refuses garbage, consumed (replayed) and expired
/// pending requests — never issuing a session for any of them.
#[tokio::test]
async fn saml_wire_metadata_login_and_acs_refusals() {
    if skip_without_database().await {
        return;
    }
    let c = saml_setup().await;
    let s = &c.state;

    // Unknown provider: honest 404.
    let (status, _) = call(s, "GET", "/sso/nope/metadata", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // SP metadata is public and names this SP.
    let (status, body) = call(s, "GET", "/sso/fake/metadata", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let raw = body.to_string();
    assert!(raw.contains("EntityDescriptor"), "{raw}");
    assert!(raw.contains("idp.p14.test") || raw.contains("localhost"), "{raw}");

    // Login start answers the SAML outbound and stores one pending request.
    let started =
        expect(s, "GET", "/sso/fake/login", &c.platform_token, None, StatusCode::OK).await;
    assert_eq!(started["protocol"], "saml", "{started}");
    let rows = oxploy_infra::db::entities::saml_pending_request::Entity::find()
        .filter(oxploy_infra::db::entities::saml_pending_request::Column::ProviderId.eq("fake"))
        .all(&s.db)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "one pending request stored");
    let relay = rows[0].relay_state.clone();
    assert_ne!(rows[0].request_id, "");

    // A garbage assertion against the live pending request is refused.
    let garbage = "PHgvaW52YWxpZC8+"; // base64 of "<invalid/>"
    let (status, body) = acs_call(s, &relay, garbage).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "garbage assertion: {body}");

    // The same RelayState presented again after consumption is a replay.
    let mut consumed: oxploy_infra::db::entities::saml_pending_request::ActiveModel =
        rows[0].clone().into();
    consumed.consumed_at = Set(Some(chrono::Utc::now().naive_utc()));
    consumed.update(&s.db).await.unwrap();
    let (status, body) = acs_call(s, &relay, garbage).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "replayed relay: {body}");
    assert!(body.to_string().contains("consumed"), "{body}");

    // An expired pending request is refused too.
    let started2 =
        expect(s, "GET", "/sso/fake/login", &c.platform_token, None, StatusCode::OK).await;
    assert_eq!(started2["protocol"], "saml", "{started2}");
    let rows2 = oxploy_infra::db::entities::saml_pending_request::Entity::find()
        .filter(oxploy_infra::db::entities::saml_pending_request::Column::ConsumedAt.is_null())
        .all(&s.db)
        .await
        .unwrap();
    let live = rows2.iter().find(|r| r.relay_state != relay).expect("second pending");
    let mut expired: oxploy_infra::db::entities::saml_pending_request::ActiveModel =
        live.clone().into();
    expired.expires_at =
        Set(chrono::Utc::now().naive_utc() - chrono::TimeDelta::try_minutes(1).unwrap());
    expired.update(&s.db).await.unwrap();
    let (status, body) = acs_call(s, &live.relay_state.clone(), garbage).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "expired pending: {body}");
    assert!(body.to_string().contains("expired"), "{body}");
}
