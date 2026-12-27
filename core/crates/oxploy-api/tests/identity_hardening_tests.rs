#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, StatusCode};
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn cookie(&self, prefix: &str) -> Option<String> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next())
            .find(|pair| pair.starts_with(prefix) && !pair.ends_with('='))
            .map(str::to_owned)
    }

    fn session(&self) -> Option<String> {
        self.cookie("__Host-oxploy_session=")
    }
}

async fn send(
    s: &AppState,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let request =
        builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let response = tower::ServiceExt::oneshot(router(s), request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes).into_owned()));
    Reply { status, headers, body }
}

fn base32_decode(text: &str) -> Vec<u8> {
    let (mut out, mut buffer, mut bits) = (Vec::new(), 0u32, 0u32);
    for ch in text.chars() {
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32,
            '2'..='7' => ch as u32 - '2' as u32 + 26,
            _ => continue,
        };
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xFF).unwrap());
        }
    }
    out
}

fn totp_code(secret: &str) -> String {
    let counter =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 30;
    let key =
        ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &base32_decode(secret));
    let digest = ring::hmac::sign(&key, &counter.to_be_bytes());
    let digest = digest.as_ref();
    let offset = (digest[19] & 0x0f) as usize;
    let value = u32::from_be_bytes(digest[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", value % 1_000_000)
}

async fn give_factor(s: &AppState, user_id: &str) -> String {
    let secret = oxploy_auth::generate_secret().unwrap();
    oxploy_infra::db::services::auth::create_two_factor(
        &s.db,
        user_id.to_owned(),
        secret.clone(),
        "[]".to_owned(),
    )
    .await
    .unwrap();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_owned()),
        two_factor_enabled: Set(Some(true)),
        ..Default::default()
    }
    .update(&s.db)
    .await
    .unwrap();
    secret
}

#[derive(Clone, Default)]
struct Idp {
    claims: Arc<Mutex<Value>>,
    base: String,
}

async fn start_idp() -> Idp {
    let claims = Arc::new(Mutex::new(Value::Null));
    let served = claims.clone();
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let claims = served.clone();
        async move {
            axum::Json(if request.method() == axum::http::Method::POST {
                json!({ "access_token": "token" })
            } else {
                claims.lock().unwrap().clone()
            })
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Idp { claims, base }
}

impl Idp {
    fn asserts(&self, sub: &str, email: &str, verified: bool) {
        *self.claims.lock().unwrap() =
            json!({ "sub": sub, "email": email, "email_verified": verified });
    }
}

async fn add_provider(s: &AppState, slug: &str, org: Option<&str>, domain: &str, base: &str) {
    let config = json!({
        "client_id": "c",
        "client_secret": "plain",
        "authorization_url": format!("{base}/authorize"),
        "token_url": format!("{base}/token"),
        "userinfo_url": format!("{base}/userinfo"),
        "scopes": "openid email",
    });
    oxploy_infra::db::entities::sso_provider::ActiveModel {
        id: Set(format!("row-{slug}")),
        issuer: Set(base.to_owned()),
        oidc_config: Set(Some(config.to_string())),
        saml_config: Set(None),
        provider_id: Set(slug.to_owned()),
        user_id: Set(None),
        organization_id: Set(org.map(str::to_owned)),
        domain: Set(domain.to_owned()),
        created_at: Set(chrono::Utc::now().naive_utc()),
    }
    .insert(&s.db)
    .await
    .unwrap();
}

fn state_of(login: &Reply) -> String {
    login.body["redirect_url"]
        .as_str()
        .expect("redirect url")
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("state="))
        .expect("state")
        .to_owned()
}

async fn oidc(s: &AppState, slug: &str, link_as: Option<&str>) -> Reply {
    let uri = match link_as {
        Some(_) => format!("/sso/{slug}/login?link=true"),
        None => format!("/sso/{slug}/login"),
    };
    let session = link_as.map(|token| format!("__Host-oxploy_session={token}"));
    let headers: Vec<(&str, &str)> = session.iter().map(|c| ("cookie", c.as_str())).collect();
    let login = send(s, "GET", &uri, &headers, None).await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.body);
    let flow = login.cookie("__Host-oxploy_flow_").expect("the flow is bound to the browser");
    send(
        s,
        "GET",
        &format!("/sso/{slug}/callback?code=x&state={}", state_of(&login)),
        &[("cookie", &flow)],
        None,
    )
    .await
}

#[tokio::test]
async fn oidc_links_an_existing_account_only_by_the_rules() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let idp = start_idp().await;
    add_provider(s, "acme", Some(&c.org1), "p14.test", &idp.base).await;

    idp.asserts("p", "platform@p14.test", true);
    let admin = oidc(s, "acme", None).await;
    assert_eq!(admin.status, StatusCode::FORBIDDEN, "an instance admin: {}", admin.body);

    idp.asserts("o", "outsider@p14.test", true);
    assert_eq!(oidc(s, "acme", None).await.status, StatusCode::FORBIDDEN, "not a member");

    idp.asserts("a", "admin1@p14.test", false);
    assert_eq!(oidc(s, "acme", None).await.status, StatusCode::FORBIDDEN, "unverified");

    idp.asserts("a", "admin1@p14.test", true);
    let linked = oidc(s, "acme", None).await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.body);
    assert_eq!(linked.body["user_id"], json!(c.admin1_id));
    assert!(linked.session().is_some());

    idp.asserts("a", "renamed@elsewhere.test", false);
    let by_subject = oidc(s, "acme", None).await;
    assert_eq!(by_subject.body["user_id"], json!(c.admin1_id), "{}", by_subject.body);

    idp.asserts("impostor", "admin1@p14.test", true);
    assert_eq!(oidc(s, "acme", None).await.status, StatusCode::FORBIDDEN, "second subject");

    idp.asserts("p", "platform@p14.test", true);
    let chosen = oidc(s, "acme", Some("platform-token")).await;
    assert_eq!(chosen.body["user_id"], json!(c.platform_id), "{}", chosen.body);
    let again = oidc(s, "acme", None).await;
    assert_eq!(again.body["user_id"], json!(c.platform_id), "{}", again.body);
}

#[tokio::test]
async fn oidc_state_works_only_in_the_browser_that_started_it() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let idp = start_idp().await;
    add_provider(s, "acme", Some(&c.org1), "p14.test", &idp.base).await;
    idp.asserts("n", "new@p14.test", true);

    let login = send(s, "GET", "/sso/acme/login", &[], None).await;
    let uri = format!("/sso/acme/callback?code=x&state={}", state_of(&login));
    let elsewhere = send(s, "GET", &uri, &[], None).await;
    assert_eq!(elsewhere.status, StatusCode::BAD_REQUEST, "{}", elsewhere.body);
    assert!(elsewhere.session().is_none());

    let flow = login.cookie("__Host-oxploy_flow_").unwrap();
    let here = send(s, "GET", &uri, &[("cookie", &flow)], None).await;
    assert_eq!(here.status, StatusCode::OK, "{}", here.body);
}

#[tokio::test]
async fn a_second_factor_holds_for_sso_and_needs_the_first_factor() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let idp = start_idp().await;
    add_provider(s, "acme", Some(&c.org1), "p14.test", &idp.base).await;
    let secret = give_factor(s, &c.admin1_id).await;
    idp.asserts("a", "admin1@p14.test", true);

    let bare = send(
        s,
        "POST",
        "/auth/2fa/challenge",
        &[],
        Some(json!({"email": "admin1@p14.test", "code": totp_code(&secret)})),
    )
    .await;
    assert_eq!(bare.status, StatusCode::UNAUTHORIZED, "a code alone: {}", bare.body);

    let callback = oidc(s, "acme", None).await;
    assert_eq!(callback.body["mfa_required"], json!(true), "{}", callback.body);
    assert!(callback.session().is_none(), "no session before the second factor");

    let pending = callback.cookie("__Host-oxploy_2fa=").expect("pending sign-in");
    let done = send(
        s,
        "POST",
        "/auth/2fa/challenge",
        &[("cookie", &pending)],
        Some(json!({"code": totp_code(&secret)})),
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert!(done.session().is_some());
}

#[tokio::test]
async fn sso_providers_stay_inside_their_organization() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    add_provider(s, "one", Some(&c.org1), "p14.test", "https://idp.one.test").await;

    for (method, body) in
        [("GET", None), ("PATCH", Some(r#"{"domain":"x.test"}"#)), ("DELETE", None)]
    {
        let (status, answer) =
            call(s, method, "/sso/providers/one", Some("owner2-token"), body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method}: {answer}");
    }
    let listed = expect(s, "GET", "/sso/providers", "owner2-token", None, StatusCode::OK).await;
    assert_eq!(listed, json!([]));

    let create = |org: Option<&str>, domain: &str| {
        let mut body = json!({
            "provider_id": "two",
            "issuer": "https://idp.two.test",
            "domain": domain,
            "oidc": {"client_id": "c", "client_secret": "s",
                     "authorization_url": "https://idp.two.test/a",
                     "token_url": "https://idp.two.test/t"},
        });
        if let Some(org) = org {
            body["organization_id"] = json!(org);
        }
        body.to_string()
    };
    let foreign = create(Some(&c.org1), "two.test");
    expect(s, "POST", "/sso/providers", "owner2-token", Some(&foreign), StatusCode::FORBIDDEN)
        .await;
    let held = create(None, "@P14.test");
    expect(s, "POST", "/sso/providers", "owner2-token", Some(&held), StatusCode::CONFLICT).await;
}

#[tokio::test]
async fn a_required_second_factor_leaves_only_enrolment() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let put = r#"{"requirement":"everyone"}"#;

    expect(s, "PUT", "/settings/mfa", "owner1-token", Some(put), StatusCode::FORBIDDEN).await;
    expect(s, "PUT", "/settings/mfa", "platform-token", Some(put), StatusCode::CONFLICT).await;
    let secret = give_factor(s, &c.platform_id).await;
    expect(s, "PUT", "/settings/mfa", "platform-token", Some(put), StatusCode::OK).await;

    add_credentials(&s.db, &c.member1_id, PASSWORD).await;
    expect(s, "GET", "/projects", "member1-token", None, StatusCode::FORBIDDEN).await;
    let me = expect(s, "GET", "/users/me", "member1-token", None, StatusCode::OK).await;
    assert_eq!(me["mfa_enrollment_required"], json!(true));

    let password = json!({"password": PASSWORD}).to_string();
    let enrolled =
        expect(s, "POST", "/auth/2fa/enroll", "member1-token", Some(&password), StatusCode::OK)
            .await;
    let code = json!({"code": totp_code(enrolled["secret"].as_str().unwrap())}).to_string();
    expect(s, "POST", "/auth/2fa/verify", "member1-token", Some(&code), StatusCode::OK).await;
    expect(s, "GET", "/projects", "member1-token", None, StatusCode::OK).await;
    expect(s, "POST", "/auth/2fa/disable", "member1-token", Some(&password), StatusCode::CONFLICT)
        .await;

    let passwordless =
        expect(s, "POST", "/auth/2fa/enroll", "admin1-token", Some("{}"), StatusCode::OK).await;
    assert!(passwordless["secret"].is_string());
    assert_ne!(secret, "");
}

#[tokio::test]
async fn an_administrator_signs_a_user_out_and_unlinks_them() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let out = format!("/admin/users/{}/sign-out", c.member1_id);
    expect(s, "POST", &out, "owner1-token", None, StatusCode::FORBIDDEN).await;
    expect(s, "POST", &out, "platform-token", None, StatusCode::OK).await;
    expect(s, "GET", "/users/me", "member1-token", None, StatusCode::UNAUTHORIZED).await;

    oxploy_infra::db::services::auth::create_account(
        &s.db,
        c.admin1_id.clone(),
        "oidc:acme".to_owned(),
        "a".to_owned(),
        None,
    )
    .await
    .unwrap();
    let list = format!("/admin/users/{}/sso-identities", c.admin1_id);
    let identities = expect(s, "GET", &list, "platform-token", None, StatusCode::OK).await;
    assert_eq!(identities[0]["provider"], json!("oidc:acme"), "{identities}");
    let one = format!("{list}/{}", identities[0]["id"].as_str().unwrap());
    expect(s, "DELETE", &one, "platform-token", None, StatusCode::OK).await;
    let left = expect(s, "GET", &list, "platform-token", None, StatusCode::OK).await;
    assert_eq!(left, json!([]));
    expect(s, "GET", "/users/me", "admin1-token", None, StatusCode::UNAUTHORIZED).await;
}

#[tokio::test]
async fn the_gate_cookie_ends_with_the_panel_session() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let domain = json!({"host": "gated.p14.test", "application_id": c.app_p1_e1}).to_string();
    expect(s, "POST", "/domains", "platform-token", Some(&domain), StatusCode::OK).await;
    let gate = json!({"enabled": true, "mode": "panel", "allow_emails": ["member1@p14.test"]});
    let gate_uri = format!("/applications/{}/access-gate", c.app_p1_e1);
    expect(s, "PUT", &gate_uri, "platform-token", Some(&gate.to_string()), StatusCode::OK).await;

    let location = |reply: &Reply| reply.headers["location"].to_str().unwrap().to_owned();
    let back = send(
        s,
        "GET",
        &format!("/edge/gate-return?rd=https://gated.p14.test/&app={}", c.app_p1_e1),
        &[("cookie", "__Host-oxploy_session=member1-token")],
        None,
    )
    .await;
    let handoff = location(&back);
    let query = handoff.split_once('?').expect("handoff query").1;
    let landed = send(s, "GET", &format!("/edge/gate-handoff?{query}"), &[], None).await;
    let pass = landed.cookie("oxploy_edge_gate=").expect("gate cookie");

    let ask = [
        ("x-forwarded-host", "gated.p14.test"),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-uri", "/"),
        ("x-forwarded-for", "203.0.113.5"),
        ("cookie", pass.as_str()),
    ];
    let open = send(s, "GET", "/edge/forward-auth", &ask, None).await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.body);

    let out = format!("/admin/users/{}/sign-out", c.member1_id);
    expect(s, "POST", &out, "platform-token", None, StatusCode::OK).await;
    let shut = send(s, "GET", "/edge/forward-auth", &ask, None).await;
    assert_ne!(shut.status, StatusCode::OK, "{}", shut.body);
}

#[tokio::test]
async fn wrong_current_passwords_are_limited() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    add_credentials(&s.db, &c.member1_id, PASSWORD).await;
    let wrong =
        json!({"current_password": "nope-nope", "new_password": "another-long-one"}).to_string();
    for _ in 0..5 {
        expect(
            s,
            "POST",
            "/users/change-password",
            "member1-token",
            Some(&wrong),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    let right =
        json!({"current_password": PASSWORD, "new_password": "another-long-one"}).to_string();
    expect(
        s,
        "POST",
        "/users/change-password",
        "member1-token",
        Some(&right),
        StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
}

#[tokio::test]
async fn emails_are_unique_without_regard_to_case() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let taken = r#"{"email":"ADMIN1@p14.test"}"#;
    expect(s, "PATCH", "/users/profile", "member1-token", Some(taken), StatusCode::CONFLICT).await;
    let other = format!("/users/{}", c.member1_id);
    expect(s, "PATCH", &other, "platform-token", Some(taken), StatusCode::CONFLICT).await;
    let bad = r#"{"email":"not-an-address"}"#;
    expect(s, "PATCH", "/users/profile", "member1-token", Some(bad), StatusCode::BAD_REQUEST).await;
    let own = r#"{"email":"Member1@p14.test"}"#;
    expect(s, "PATCH", "/users/profile", "member1-token", Some(own), StatusCode::OK).await;

    let raced =
        oxploy_infra::db::services::auth::create_user(&s.db, "Admin1@P14.test".to_owned(), false)
            .await;
    assert!(raced.is_err(), "the database refuses it too");
}

#[tokio::test]
async fn rows_that_already_collide_keep_working() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    s.db.execute_unprepared(r#"ALTER TABLE "user" DISABLE TRIGGER user_email_case_unique"#)
        .await
        .unwrap();
    let twin = ulid::Ulid::new().to_string();
    add_user(&s.db, &twin, "MEMBER1@p14.test", "user").await;
    s.db.execute_unprepared(r#"ALTER TABLE "user" ENABLE TRIGGER user_email_case_unique"#)
        .await
        .unwrap();

    let name = r#"{"first_name":"Still","email":"MEMBER1@p14.test"}"#;
    let twin_uri = format!("/users/{twin}");
    expect(s, "PATCH", &twin_uri, "platform-token", Some(name), StatusCode::OK).await;
    let find = |email: &'static str| async move {
        oxploy_infra::db::services::auth::find_user_by_email(&s.db, email)
            .await
            .unwrap()
            .map(|u| u.id)
    };
    assert_eq!(find("member1@p14.test").await, Some(c.member1_id.clone()));
    assert_eq!(find("MEMBER1@p14.test").await, Some(twin));
    assert_eq!(find("Member1@p14.test").await, None, "neither is guessed at");
}

#[tokio::test]
async fn forwarded_addresses_count_only_from_a_proxy() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    add_credentials(&s.db, &c.member1_id, PASSWORD).await;
    let member = c.member1_id.as_str();
    let ip_of = |peer: &'static str| async move {
        let mut request = Request::builder()
            .method("POST")
            .uri("/auth/login")
            .header("content-type", "application/json")
            .header("x-forwarded-for", "198.51.100.7")
            .body(Body::from(
                json!({"email": "member1@p14.test", "password": PASSWORD}).to_string(),
            ))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer.parse().unwrap()));
        let response = tower::ServiceExt::oneshot(router(s), request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        oxploy_infra::db::entities::session::Entity::find()
            .filter(oxploy_infra::db::entities::session::Column::UserId.eq(member))
            .filter(oxploy_infra::db::entities::session::Column::IpAddress.is_not_null())
            .all(&s.db)
            .await
            .unwrap()
            .into_iter()
            .max_by_key(|row| row.created_at)
            .and_then(|row| row.ip_address)
    };
    assert_eq!(ip_of("203.0.113.9:40000").await.as_deref(), Some("203.0.113.9"));
    assert_eq!(ip_of("10.0.0.2:40000").await.as_deref(), Some("198.51.100.7"));
}

#[tokio::test]
async fn accounts_from_before_links_keep_their_single_sign_on() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let idp = start_idp().await;
    add_provider(s, "entra", None, "elsewhere.test", &idp.base).await;
    let unverified = |sub: &str, email: &str| {
        *idp.claims.lock().unwrap() = json!({ "sub": sub, "email": email });
    };

    unverified("m", "member1@p14.test");
    assert_eq!(oidc(s, "entra", None).await.status, StatusCode::FORBIDDEN, "not from before");

    for user_id in [&c.member1_id, &c.platform_id] {
        oxploy_infra::db::entities::sso_email_match::ActiveModel { user_id: Set(user_id.clone()) }
            .insert(&s.db)
            .await
            .unwrap();
    }
    idp.asserts("m", "member1@p14.test", false);
    assert_eq!(oidc(s, "entra", None).await.status, StatusCode::FORBIDDEN, "refused by the host");

    unverified("m", "member1@p14.test");
    let known = oidc(s, "entra", None).await;
    assert_eq!(known.body["user_id"], json!(c.member1_id), "{}", known.body);
    unverified("other", "member1@p14.test");
    assert_eq!(oidc(s, "entra", None).await.status, StatusCode::FORBIDDEN, "only once");

    unverified("platform@p14.test", "");
    let admin = oidc(s, "entra", None).await;
    assert_eq!(admin.body["user_id"], json!(c.platform_id), "{}", admin.body);
}

#[tokio::test]
async fn an_organization_does_not_take_over_an_account_from_before_links() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let idp = start_idp().await;
    add_provider(s, "acme", Some(&c.org1), "p14.test", &idp.base).await;
    for user_id in [&c.outsider_id, &c.platform_id] {
        oxploy_infra::db::entities::sso_email_match::ActiveModel { user_id: Set(user_id.clone()) }
            .insert(&s.db)
            .await
            .unwrap();
    }
    for email in ["outsider@p14.test", "platform@p14.test"] {
        idp.asserts("x", email, true);
        assert_eq!(oidc(s, "acme", None).await.status, StatusCode::FORBIDDEN, "{email}");
    }
}

#[tokio::test]
async fn a_user_made_by_an_administrator_works_in_the_organization() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    for (uri, email) in [("/users", "one@p14.test"), ("/users/with-credentials", "two@p14.test")] {
        let body = json!({ "email": email, "password": "a-long-password" }).to_string();
        let made = expect(s, "POST", uri, "owner1-token", Some(&body), StatusCode::OK).await;
        let id = made["id"].as_str().unwrap();
        add_session(&s.db, id, email).await;
        let seen = expect(s, "GET", "/projects", email, None, StatusCode::OK).await;
        let seen = seen.to_string();
        assert!(seen.contains(&c.p1) && !seen.contains(&c.p3), "{seen}");
    }
}
