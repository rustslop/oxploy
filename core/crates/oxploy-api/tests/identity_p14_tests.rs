#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! P14 verification wire suites: S01 RBAC, S03 account lifecycle, S04 token
//! scopes, S05 OAuth providers, S10 groups/capabilities/service users,
//! S11 step-up/CLI login/setup token, S12 trusted origins.
//!
//! Every test drives the real HTTP surface (`build_api_v1_no_rate_limit`)
//! against real Postgres with sessions/API keys inserted the way the
//! production extractors read them, so a green run is behaviour, not shape.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery staple 42";

// ---------------------------------------------------------------- fixtures

async fn add_user(db: &DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_owned()),
        first_name: Set("P14".to_owned()),
        last_name: Set("Test".to_owned()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_owned()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(email.to_owned()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set(role.to_owned()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        license_key: Set(None),
        is_valid_enterprise_license: Set(false),
        stripe_customer_id: Set(None),
        stripe_subscription_id: Set(None),
        servers_quantity: Set(0),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn add_session(db: &DatabaseConnection, user_id: &str, token: &str) {
    add_session_with_org(db, user_id, token, None).await;
}

async fn add_session_with_org(
    db: &DatabaseConnection,
    user_id: &str,
    token: &str,
    active_org: Option<&str>,
) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(format!("session-{token}")),
        user_id: Set(user_id.to_owned()),
        token: Set(oxploy_auth::hash_session_token(token)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(active_org.map(str::to_owned)),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn add_credentials(db: &DatabaseConnection, user_id: &str, password: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::account::ActiveModel {
        id: Set(format!("account-{user_id}")),
        account_id: Set(format!("account-{user_id}")),
        user_id: Set(user_id.to_owned()),
        provider_id: Set("credentials".to_owned()),
        password: Set(Some(oxploy_auth::hash_password(password).unwrap())),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        access_token: Set(None),
        refresh_token: Set(None),
        id_token: Set(None),
        access_token_expires_at: Set(None),
        refresh_token_expires_at: Set(None),
        scope: Set(None),
        is2fa_enabled: Set(false),
        confirmation_token: Set(None),
        confirmation_expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn add_member(db: &DatabaseConnection, org_id: &str, user_id: &str, role: &str) -> String {
    add_member_scoped(db, org_id, user_id, role, None, None, None).await
}

#[allow(clippy::too_many_arguments)]
async fn add_member_scoped(
    db: &DatabaseConnection,
    org_id: &str,
    user_id: &str,
    role: &str,
    accessed_projects: Option<Vec<String>>,
    accessed_environments: Option<Vec<String>>,
    tiers: Option<Value>,
) -> String {
    let member_id = format!("member-{user_id}");
    let ids = |v: &Option<Vec<String>>| {
        v.as_ref().map(|list| Value::Array(list.iter().map(|i| Value::String(i.clone())).collect()))
    };
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set(member_id.clone()),
        organization_id: Set(org_id.to_owned()),
        user_id: Set(user_id.to_owned()),
        role: Set(role.to_owned()),
        created_at: Set(chrono::Utc::now().naive_utc()),
        team_id: Set(None),
        is_default: Set(false),
        can_create_projects: Set(false),
        can_access_to_ssh_keys: Set(false),
        can_create_services: Set(false),
        can_delete_projects: Set(false),
        can_delete_services: Set(false),
        can_access_to_docker: Set(false),
        can_access_to_api: Set(false),
        can_access_to_git_providers: Set(false),
        can_access_to_traefik_files: Set(false),
        can_delete_environments: Set(false),
        can_create_environments: Set(false),
        accessed_projects: Set(ids(&accessed_projects)),
        accessed_environments: Set(ids(&accessed_environments)),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(tiers),
    }
    .insert(db)
    .await
    .unwrap();
    member_id
}

fn router(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn call(
    state: &AppState,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (StatusCode, Value) {
    call_headers(state, method, uri, token, body, &[]).await
}

async fn call_headers(
    state: &AppState,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<&str>,
    extra: &[(&str, &str)],
) -> (StatusCode, Value) {
    let app = router(state);
    let mut builder =
        Request::builder().method(method).uri(uri).header("x-forwarded-for", "127.0.0.1");
    if let Some(token) = token {
        if let Some(bearer) = token.strip_prefix("Bearer ") {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
        } else {
            builder = builder.header(header::COOKIE, format!("__Host-oxploy_session={token}"));
        }
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Body::from(body.unwrap_or_default().to_owned())).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

async fn expect(
    state: &AppState,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<&str>,
    want: StatusCode,
) -> Value {
    let (status, value) = call(state, method, uri, Some(token), body).await;
    assert_eq!(status, want, "{method} {uri}: {value}");
    value
}

struct Cast {
    state: AppState,
    owner1_id: String,
    org1: String,
    org2: String,
    owner1_token: String,
    admin_token: String,
    member_token: String,
    outsider_token: String,
    platform_token: String,
    p1: String,
    p2: String,
    p3: String,
    e1: String,
    app_p1_e1: String,
    app_p1_e2: String,
    app_p2: String,
}

async fn cast() -> Cast {
    let db = create_test_db_core().await;
    // ULID ids: the auth context parses the session's user id as a ULID and
    // falls back to a fresh one otherwise, which would hide every membership.
    let platform_id = ulid::Ulid::new().to_string();
    let owner1_id = ulid::Ulid::new().to_string();
    let owner2_id = ulid::Ulid::new().to_string();
    let admin1_id = ulid::Ulid::new().to_string();
    let member1_id = ulid::Ulid::new().to_string();
    let outsider_id = ulid::Ulid::new().to_string();
    add_user(&db, &platform_id, "platform@p14.test", "admin").await;
    add_user(&db, &owner1_id, "owner1@p14.test", "user").await;
    add_user(&db, &owner2_id, "owner2@p14.test", "user").await;
    add_user(&db, &admin1_id, "admin1@p14.test", "user").await;
    add_user(&db, &member1_id, "member1@p14.test", "user").await;
    add_user(&db, &outsider_id, "outsider@p14.test", "user").await;
    add_session(&db, &platform_id, "platform-token").await;
    add_session(&db, &owner1_id, "owner1-token").await;
    add_session(&db, &owner2_id, "owner2-token").await;
    add_session(&db, &admin1_id, "admin1-token").await;
    add_session(&db, &member1_id, "member1-token").await;
    add_session(&db, &outsider_id, "outsider-token").await;

    let org1 = oxploy_infra::db::services::core::create_organization(
        &db,
        "Org One".to_owned(),
        owner1_id.clone(),
    )
    .await
    .unwrap()
    .id;
    let org2 = oxploy_infra::db::services::core::create_organization(
        &db,
        "Org Two".to_owned(),
        owner2_id.clone(),
    )
    .await
    .unwrap()
    .id;
    add_member(&db, &org1, &admin1_id, "admin").await;
    add_member(&db, &org2, &outsider_id, "member").await;

    let state = AppState::new_test(db);
    let mk_project = |name: &str, org: &str| {
        let name = name.to_owned();
        let org = org.to_owned();
        let state = state.clone();
        async move {
            let body = json!({ "name": name, "organization_id": org }).to_string();
            let value =
                expect(&state, "POST", "/projects", "platform-token", Some(&body), StatusCode::OK)
                    .await;
            value["id"].as_str().unwrap().to_owned()
        }
    };
    let p1 = mk_project("p1", &org1).await;
    let p2 = mk_project("p2", &org1).await;
    let p3 = mk_project("p3", &org2).await;
    let mk_env = |name: &str, project: &str| {
        let name = name.to_owned();
        let project = project.to_owned();
        let state = state.clone();
        async move {
            let body = json!({ "name": name }).to_string();
            let uri = format!("/projects/{project}/environments");
            let value =
                expect(&state, "POST", &uri, "platform-token", Some(&body), StatusCode::OK).await;
            value["id"].as_str().unwrap().to_owned()
        }
    };
    let e1 = mk_env("e1", &p1).await;
    let e2 = mk_env("e2", &p1).await;
    let app_p1_e1 = oxploy_infra::db::services::core::create_application(
        &state.db,
        "app-p1-e1".to_owned(),
        "app-p1-e1".to_owned(),
        e1.clone(),
    )
    .await
    .unwrap()
    .application_id;
    let app_p1_e2 = oxploy_infra::db::services::core::create_application(
        &state.db,
        "app-p1-e2".to_owned(),
        "app-p1-e2".to_owned(),
        e2.clone(),
    )
    .await
    .unwrap()
    .application_id;
    let p2_envs = oxploy_infra::db::services::core::find_environments_by_project(&state.db, &p2)
        .await
        .unwrap();
    let app_p2 = oxploy_infra::db::services::core::create_application(
        &state.db,
        "app-p2".to_owned(),
        "app-p2".to_owned(),
        p2_envs[0].environment_id.clone(),
    )
    .await
    .unwrap()
    .application_id;

    add_member_scoped(
        &state.db,
        &org1,
        &member1_id,
        "member",
        Some(vec![p1.clone()]),
        Some(vec![e1.clone()]),
        Some(json!({ e1.clone(): "read" })),
    )
    .await;

    Cast {
        state,
        owner1_id,
        org1,
        org2,
        owner1_token: "owner1-token".to_owned(),
        admin_token: "admin1-token".to_owned(),
        member_token: "member1-token".to_owned(),
        outsider_token: "outsider-token".to_owned(),
        platform_token: "platform-token".to_owned(),
        p1,
        p2,
        p3,
        e1,
        app_p1_e1,
        app_p1_e2,
        app_p2,
    }
}

// ------------------------------------------------------------------ P14.S01

#[tokio::test]
async fn rbac_scoped_member_matrix_and_cross_org_404() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;

    let mine = expect(s, "GET", "/organizations/mine", &c.owner1_token, None, StatusCode::OK).await;
    assert!(
        mine.as_array().unwrap().iter().any(|o| o["id"].as_str() == Some(c.org1.as_str())),
        "owner /mine must contain its org: {mine}"
    );
    let members = expect(
        s,
        "GET",
        &format!("/organizations/{}/members", c.org1),
        &c.owner1_token,
        None,
        StatusCode::OK,
    )
    .await;
    let owner_row = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["user_id"].as_str() == Some(c.owner1_id.as_str()))
        .expect("the owner must appear in the member list");
    assert_eq!(owner_row["role"], "owner", "{owner_row}");
    assert_eq!(owner_row["is_default"], true, "{owner_row}");

    for (label, token, project, want) in [
        ("owner p2", &c.owner1_token, &c.p2, StatusCode::OK),
        ("admin p2", &c.admin_token, &c.p2, StatusCode::OK),
        ("member p1", &c.member_token, &c.p1, StatusCode::OK),
        ("member p2 (same org, out of scope)", &c.member_token, &c.p2, StatusCode::NOT_FOUND),
        ("member p3 (cross-org)", &c.member_token, &c.p3, StatusCode::NOT_FOUND),
        ("outsider p1 (cross-org)", &c.outsider_token, &c.p1, StatusCode::NOT_FOUND),
    ] {
        let (status, body) =
            call(s, "GET", &format!("/projects/{project}"), Some(token), None).await;
        assert_eq!(status, want, "{label}: {body}");
    }

    let list = expect(s, "GET", "/projects", &c.member_token, None, StatusCode::OK).await;
    let ids: Vec<&str> =
        list["data"].as_array().unwrap().iter().filter_map(|p| p["id"].as_str()).collect();
    assert_eq!(ids, vec![c.p1.as_str()], "scoped member list: {list}");

    let (status, _) =
        call(s, "GET", &format!("/organizations/{}", c.org2), Some(&c.member_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) =
        call(s, "GET", &format!("/organizations/{}", c.org1), Some(&c.member_token), None).await;
    assert_eq!(status, StatusCode::OK);

    let orgs = expect(s, "GET", "/organizations", &c.member_token, None, StatusCode::OK).await;
    let org_ids: Vec<&str> =
        orgs["data"].as_array().unwrap().iter().filter_map(|o| o["id"].as_str()).collect();
    assert_eq!(org_ids, vec![c.org1.as_str()], "member org list must be its own only: {orgs}");
    let all = expect(s, "GET", "/organizations", &c.platform_token, None, StatusCode::OK).await;
    let all_ids: Vec<&str> =
        all["data"].as_array().unwrap().iter().filter_map(|o| o["id"].as_str()).collect();
    assert!(all_ids.contains(&c.org1.as_str()) && all_ids.contains(&c.org2.as_str()), "{all}");

    let envs = expect(
        s,
        "GET",
        &format!("/projects/{}/environments", c.p1),
        &c.member_token,
        None,
        StatusCode::OK,
    )
    .await;
    let env_ids: Vec<&str> =
        envs["data"].as_array().unwrap().iter().filter_map(|e| e["id"].as_str()).collect();
    assert_eq!(env_ids, vec![c.e1.as_str()], "{envs}");

    let (status, body) = call(
        s,
        "POST",
        &format!("/applications/{}/deploy", c.app_p1_e1),
        Some(&c.member_token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "read tier must refuse deploy: {body}");
    assert!(body.to_string().contains("tier"), "the refusal must name the tier: {body}");

    let (status, body) = call(
        s,
        "POST",
        &format!("/applications/{}/deploy", c.app_p1_e2),
        Some(&c.member_token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "out-of-scope environment must 404: {body}");
    let (status, body) = call(
        s,
        "POST",
        &format!("/applications/{}/deploy", c.app_p2),
        Some(&c.member_token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "out-of-scope project must 404: {body}");

    let (status, body) = call(
        s,
        "POST",
        &format!("/applications/{}/deploy", c.app_p1_e1),
        Some(&c.owner1_token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "owner deploy: {body}");
}

/// The route table test (P14.S01 Do): every GET route in the OpenAPI table
/// refuses an anonymous caller, except the checked-in public allow-list.
const PUBLIC_ROUTES: &[&str] = &[
    "/whitelabel/public",
    "/auth/passkey/status",
    "/auth/oauth/providers",
    "/health",
    "/api/openapi.json",
    "/mcp",
    "/metrics",
    "/ready",
    "/settings/cloud",
    "/settings/health",
    // Public by design: the proxy's ACME ask (no session exists there)
    // and the uploaded branding files the login page prints.
    "/tls/ask",
    // The invitation a token names: the token is the credential, and a bad
    // one answers the uniform 400 every token route gives.
    "/invitations/{token}",
    "/whitelabel/logo",
    "/whitelabel/favicon",
    // Mounted by app() only, like /mcp and /metrics: the plugin config
    // callback refuses an anonymous caller there (401 without the
    // per-start plugin token), but this sweep drives the inner router.
    "/plugins/callback/{name}/config",
    // Public by design (APM-013): a published status page needs no login;
    // an unpublished or unknown slug answers the same 404.
    "/status/{slug}",
    // Public by design (P25): the edge entry and challenge endpoints a
    // browser lands on from an application's own origin, through the
    // proxy's /.oxploy/ route. Their credentials are the gate and
    // clearance cookies, not a panel session.
    "/edge/cache",
    "/edge/entry",
    "/edge/gate-return",
    "/edge/gate-sign-out",
    "/edge/challenge",
    // Public by design (P26): a sandbox preview URL carries its own random
    // preview token; disabled previews answer 403 without a session.
    "/sandbox-preview/{preview_id}/{token}",
    // Public by design (P24): email tracking pixel and click redirect;
    // the token is the credential.
    "/app-services/v1/track/open/{token}",
    "/app-services/v1/track/click/{token}",
];

#[tokio::test]
async fn rbac_route_table_anonymous_gets_are_refused() {
    if skip_without_database().await {
        return;
    }
    // `/auth/oauth/*` is the public sign-in entry (authorize + callback);
    // `/api/openapi.json`, `/mcp` and `/metrics` are mounted by `app()` only,
    // not by the inner router this sweep drives, and answer there.
    let state = AppState::new_test(create_test_db_core().await);
    let doc = oxploy_api::docs::openapi_json().unwrap();
    let paths = doc["paths"].as_object().unwrap();
    let mut problems = Vec::new();
    let mut checked = 0usize;
    for path in paths.keys() {
        if PUBLIC_ROUTES.contains(&path.as_str())
            || path.starts_with("/auth/oauth/")
            || (path.starts_with("/sso/") && path.ends_with("/callback"))
            // WebSocket routes mount in `app()`, not in the inner router this
            // sweep drives; their authentication is covered by ws_auth_tests.
            || path.starts_with("/ws/")
        {
            continue;
        }
        if path.contains("/sso/") && (path.ends_with("/metadata") || path.ends_with("/login")) {
            continue;
        }
        if paths.get(path.as_str()).and_then(|item| item.get("get")).is_none() {
            continue;
        }
        let uri = substitute_params(path);
        let (status, body) = call(&state, "GET", &uri, None, None).await;
        checked += 1;
        if status != StatusCode::UNAUTHORIZED {
            problems.push(format!("GET {uri} answered {status}: {body}"));
        }
    }
    assert!(checked > 100, "the sweep must cover the route table, checked {checked}");
    assert!(problems.is_empty(), "anonymous GETs that were not refused:\n{}", problems.join("\n"));
}

fn substitute_params(uri: &str) -> String {
    let mut out = String::with_capacity(uri.len());
    let mut rest = uri;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        out.push('x');
        if let Some(close) = rest[open..].find('}') {
            rest = &rest[open + close + 1..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}
