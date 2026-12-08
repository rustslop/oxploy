#![allow(clippy::unwrap_used, clippy::expect_used)]
//! P14.S07 / IAM-020 — SCIM 2.0 conformance wire suite (RFC 7643 + RFC 7644).
//!
//! Every test walks the RFC clause it cites over the real HTTP surface
//! (`build_api_v1_no_rate_limit`) against real Postgres. The step's
//! acceptance is "a SCIM conformance run passes for the implemented
//! resources": this suite IS that run for the subset this server
//! implements (Users list/get/create/delete with `userName eq` filtering
//! and pagination, Groups mapped to roles, hashed provider tokens).
//! Operations outside the implemented subset are asserted to fail honestly
//! with 4xx, never to fake success (decision D-13).
//!
//! Run with: `cargo test -p oxploy-api scim_`

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

const SCIM_TOKEN: &str = "scim-conformance-bearer-token";
const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const LIST_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:ListResponse";

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

async fn add_user(state: &AppState, email: &str) -> String {
    oxploy_infra::db::services::auth::create_user(&state.db, email.to_owned(), false)
        .await
        .unwrap()
        .id
}

async fn add_org(state: &AppState, id: &str, owner_id: &str) {
    oxploy_infra::db::entities::organization::ActiveModel {
        id: Set(id.to_owned()),
        name: Set(id.to_owned()),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(chrono::Utc::now().naive_utc()),
        metadata: Set(None),
        owner_id: Set(owner_id.to_owned()),
        default_role: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

async fn add_member(state: &AppState, org_id: &str, user_id: &str, role: &str) {
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set(format!("member-{org_id}-{user_id}")),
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
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

async fn add_provider(state: &AppState, organization_id: Option<&str>) {
    oxploy_infra::db::entities::scim_provider::ActiveModel {
        id: Set("conformance-scim-provider".to_string()),
        provider_id: Set("okta".to_string()),
        scim_token: Set(oxploy_auth::hash_session_token(SCIM_TOKEN)),
        organization_id: Set(organization_id.map(str::to_owned)),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

/// The happy-path fixture: org-acme with a platform owner (no member row),
/// `n_members` plain members, one admin-role member, plus org-globex with
/// one member and one user in no organization at all. The SCIM token is
/// bound to org-acme, so every globex/orphan row is cross-tenant noise the
/// handlers must never leak.
async fn conformance_state(n_members: usize) -> AppState {
    let state = AppState::new_test(create_test_db_core().await);
    let owner = add_user(&state, "owner@platform.test").await;
    add_org(&state, "org-acme", &owner).await;
    add_org(&state, "org-globex", &owner).await;
    for i in 0..n_members {
        let uid = add_user(&state, &format!("member{i}@acme.test")).await;
        add_member(&state, "org-acme", &uid, "member").await;
    }
    let admin_uid = add_user(&state, "orgadmin@acme.test").await;
    add_member(&state, "org-acme", &admin_uid, "admin").await;
    let outsider = add_user(&state, "bob@globex.test").await;
    add_member(&state, "org-globex", &outsider, "member").await;
    add_user(&state, "orphan@nowhere.test").await;
    add_provider(&state, Some("org-acme")).await;
    state
}

/// Issue one request against the API as the SCIM provider; returns
/// (status, Location header, parsed body).
async fn scim_call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, Option<String>, Value) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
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
    let location =
        resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, location, json)
}

async fn list_users(state: &AppState, query: &str) -> (StatusCode, Value) {
    let uri = if query.is_empty() {
        "/scim/v2/Users".to_owned()
    } else {
        format!("/scim/v2/Users?{query}")
    };
    let (status, _loc, body) = scim_call(state, "GET", &uri, None).await;
    (status, body)
}

/// `GET /Users?filter=<raw>` with the filter value URL-encoded, the way a
/// real SCIM client sends it (spaces and quotes are not URI-safe).
async fn list_users_filter(state: &AppState, raw: &str) -> (StatusCode, Value) {
    let q = serde_urlencoded::to_string([("filter", raw)]).unwrap();
    list_users(state, &q).await
}

async fn member_role(db: &DatabaseConnection, org_id: &str, user_id: &str) -> Option<String> {
    use oxploy_infra::db::entities::member;
    member::Entity::find()
        .filter(member::Column::OrganizationId.eq(org_id.to_owned()))
        .filter(member::Column::UserId.eq(user_id.to_owned()))
        .one(db)
        .await
        .unwrap()
        .map(|m| m.role)
}

/// Probe a session's liveness: `GET /users/me` with the session cookie.
async fn me_status(app: &axum::Router, cookie: &str) -> StatusCode {
    let req =
        Request::builder().uri("/users/me").header("cookie", cookie).body(Body::empty()).unwrap();
    tower::ServiceExt::oneshot(app.clone(), req).await.unwrap().status()
}

// ---------------------------------------------------------------------------
// Users: ListResponse envelope, filter, pagination (RFC 7644 §3.4.2)
// ---------------------------------------------------------------------------

/// RFC 7644 §3.4.2: a query answers `200` with a ListResponse carrying the
/// ListResponse schema URN, `totalResults`, `startIndex`, `itemsPerPage`
/// and `Resources`, each resource carrying the User schema URN
/// (RFC 7643 §3.1/§4.1) — and only the provider organization's members.
#[tokio::test]
async fn scim_conformance_list_users_envelope() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;
    let (status, body) = list_users(&state, "").await;

    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["schemas"][0], json!(LIST_SCHEMA), "body: {body}");
    // 2 plain members + 1 org admin, never the owner (no member row), the
    // globex member or the orphan.
    assert_eq!(body["totalResults"], json!(3), "body: {body}");
    assert_eq!(body["startIndex"], json!(1), "body: {body}");
    assert_eq!(body["itemsPerPage"], json!(3), "body: {body}");
    let resources = body["Resources"].as_array().expect("Resources array");
    assert_eq!(resources.len(), 3);
    for r in resources {
        assert_eq!(r["schemas"][0], json!(USER_SCHEMA));
        assert!(r["id"].is_string(), "every resource carries an id");
        assert!(r["userName"].is_string(), "every resource carries a userName");
        assert!(r["active"].is_boolean(), "every resource carries active");
    }
    let names: Vec<&str> = resources.iter().map(|r| r["userName"].as_str().unwrap()).collect();
    assert!(!names.contains(&"bob@globex.test"), "cross-tenant leak: {names:?}");
    assert!(!names.contains(&"orphan@nowhere.test"), "orphan leak: {names:?}");
}

/// RFC 7644 §3.4.2.4 Table 6: `count=0` means "no resource results are to
/// be returned except for `totalResults`".
#[tokio::test]
async fn scim_conformance_pagination_count_zero_returns_total_only() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(3).await;
    let (status, body) = list_users(&state, "count=0").await;

    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["totalResults"], json!(4), "body: {body}");
    assert_eq!(body["itemsPerPage"], json!(0), "body: {body}");
    assert!(
        body["Resources"].as_array().is_none_or(|r| r.is_empty()),
        "count=0 must not return resources: {body}"
    );
}

/// RFC 7644 §3.4.2.4: `count` caps the page (the server MAY return fewer),
/// `startIndex` windows into the set (1-based, <1 read as 1), and
/// `totalResults` stays the full match count on every page. A negative
/// count SHALL be read as 0.
#[tokio::test]
async fn scim_conformance_pagination_windows_the_results() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;

    let (_, p1) = list_users(&state, "startIndex=1&count=2").await;
    assert_eq!(p1["totalResults"], json!(3));
    assert_eq!(p1["itemsPerPage"], json!(2));
    assert_eq!(p1["startIndex"], json!(1));
    assert_eq!(p1["Resources"].as_array().unwrap().len(), 2);

    let (_, p2) = list_users(&state, "startIndex=3&count=2").await;
    assert_eq!(p2["totalResults"], json!(3), "totalResults is the whole match, not the page");
    assert_eq!(p2["Resources"].as_array().unwrap().len(), 1, "the tail page is short");
    assert_eq!(p2["itemsPerPage"], json!(1), "itemsPerPage is what was returned");

    // The two windows partition the result set (order is unspecified, so
    // prove disjointness, not sequence).
    let names = |p: &Value| -> Vec<String> {
        p["Resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["userName"].as_str().unwrap().to_owned())
            .collect()
    };
    let (n1, n2) = (names(&p1), names(&p2));
    assert!(!n1.iter().any(|n| n2.contains(n)), "pages overlap: {n1:?} {n2:?}");
    assert_eq!(n1.len() + n2.len(), 3);

    // startIndex beyond the end: an empty page, not an error.
    let (status, p3) = list_users(&state, "startIndex=99").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(p3["totalResults"], json!(3));
    assert!(p3["Resources"].as_array().is_none_or(|r| r.is_empty()));

    // startIndex < 1 is read as 1 (Table 6), negative count as 0.
    let (_, p4) = list_users(&state, "startIndex=0&count=1").await;
    assert_eq!(p4["startIndex"], json!(1));
    assert_eq!(p4["Resources"].as_array().unwrap().len(), 1);
    let (_, p5) = list_users(&state, "count=-1").await;
    assert_eq!(p5["itemsPerPage"], json!(0));
    assert!(p5["Resources"].as_array().is_none_or(|r| r.is_empty()));
}

/// RFC 7644 §3.4.2.2: `userName eq "value"` filters (attribute and
/// operator case-insensitive); `userName` is `caseExact: false`
/// (RFC 7643 §7) so the comparison ignores case. Anything outside the
/// subset is a 400, never a wider or narrower match.
#[tokio::test]
async fn scim_conformance_filter_username_eq() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;

    let (status, body) = list_users_filter(&state, r#"userName eq "member0@acme.test""#).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["totalResults"], json!(1), "body: {body}");
    assert_eq!(body["Resources"][0]["userName"], json!("member0@acme.test"));

    // Operator and attribute case-insensitivity (§3.4.2.2), value ignoring
    // case (RFC 7643 §7 caseExact: false).
    let (_, body) = list_users_filter(&state, r#"Username Eq "MEMBER0@ACME.TEST""#).await;
    assert_eq!(body["totalResults"], json!(1), "body: {body}");

    // An unsupported filter shape is 400, not a silent match-all.
    let (status, _) = list_users_filter(&state, r#"emails sw "a""#).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ---------------------------------------------------------------------------
// Users: retrieve, create, duplicate (RFC 7644 §3.4.1, §3.3, §3.12)
// ---------------------------------------------------------------------------

/// RFC 7644 §3.4.1: `GET /Users/{id}` returns `200` with the resource, and
/// `404` for an unknown id. §3.4.2's tenant scope applies per-id too: a
/// user outside the provider organization is a 404, not a cross-tenant
/// read.
#[tokio::test]
async fn scim_conformance_get_user_by_id() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;
    let (status, _, body) =
        scim_call(&state, "POST", "/scim/v2/Users", Some(r#"{"userName":"retrieved@acme.test"}"#))
            .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let id = body["id"].as_str().unwrap().to_owned();

    let (status, _, got) = scim_call(&state, "GET", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "body: {got}");
    assert_eq!(got["schemas"][0], json!(USER_SCHEMA));
    assert_eq!(got["id"], json!(id));
    assert_eq!(got["userName"], json!("retrieved@acme.test"));
    assert_eq!(got["active"], json!(true));

    let (status, _, _) = scim_call(&state, "GET", "/scim/v2/Users/does-not-exist", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Cross-tenant: globex's member must be a 404 through the acme token.
    let bob = oxploy_infra::db::services::auth::find_user_by_email(&state.db, "bob@globex.test")
        .await
        .unwrap()
        .unwrap();
    let (status, _, body) =
        scim_call(&state, "GET", &format!("/scim/v2/Users/{}", bob.id), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant read leaked: {body}");
}

/// RFC 7644 §3.3: `POST /Users` answers `201` with the created resource
/// and a `Location` header, and the created user is visible to the
/// provider's own queries (org-joined as a plain member — the group/role
/// surface moves them later). §3.12 duplicate: `409`.
#[tokio::test]
async fn scim_conformance_create_user_and_duplicate() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;

    let (status, location, body) = scim_call(
        &state,
        "POST",
        "/scim/v2/Users",
        Some(r#"{"userName":"provisioned@acme.test","displayName":"Prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["schemas"][0], json!(USER_SCHEMA));
    assert_eq!(body["userName"], json!("provisioned@acme.test"));
    let location = location.expect("201 must carry Location (§3.3)");
    assert!(location.contains("/scim/v2/Users/"), "Location: {location}");

    // Visible to the provider's own list, joined as a plain member.
    let (_, listed) = list_users_filter(&state, r#"userName eq "provisioned@acme.test""#).await;
    assert_eq!(listed["totalResults"], json!(1), "created user not listed: {listed}");
    let id = body["id"].as_str().unwrap();
    assert_eq!(
        member_role(&state.db, "org-acme", id).await.as_deref(),
        Some("member"),
        "a provisioned user joins the provider organization as a member"
    );

    // Missing userName is refused: axum's Json rejection answers 422 for
    // payload data errors (a 4xx, per RFC 7644 §3.4.2's invalid-payload
    // handling) — never a fake success.
    let (status, _, _) =
        scim_call(&state, "POST", "/scim/v2/Users", Some(r#"{"displayName":"No Id"}"#)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "userName is required");

    // Duplicate userName: 409 (§3.12 / house Conflict mapping).
    let (status, _, body) = scim_call(
        &state,
        "POST",
        "/scim/v2/Users",
        Some(r#"{"userName":"provisioned@acme.test"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
}

// ---------------------------------------------------------------------------
// Deprovisioning: disable + end sessions (RFC 7644 §3.6 + the step's
// acceptance line)
// ---------------------------------------------------------------------------

/// RFC 7644 §3.6 `DELETE /Users/{id}` answers `204`. This server's
/// deprovisioning DISABLES the user (permanent ban; the row stays for
/// audit) and ends their sessions. The step's acceptance: the session is
/// gone within 30 seconds — here it is gone immediately.
#[tokio::test]
async fn scim_conformance_delete_user_disables_and_ends_sessions_within_30s() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;
    let (status, _, body) = scim_call(
        &state,
        "POST",
        "/scim/v2/Users",
        Some(r#"{"userName":"deprovision@acme.test"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let id = body["id"].as_str().unwrap().to_owned();

    // Give the provisioned user a live session.
    let session_token = "live-session-of-deprovisioned-user";
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("deprovision-session".to_string()),
        user_id: Set(id.clone()),
        token: Set(oxploy_auth::hash_session_token(session_token)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(&state.db)
    .await
    .unwrap();

    // The session works before deprovisioning.
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let cookie = format!("__Host-oxploy_session={session_token}");
    assert_eq!(me_status(&app, &cookie).await, StatusCode::OK, "session must be live first");

    // Deprovision.
    let started = std::time::Instant::now();
    let (status, _, body) =
        scim_call(&state, "DELETE", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "body: {body}");
    let elapsed = started.elapsed();

    // The acceptance line: the session ends within 30 seconds.
    let after = me_status(&app, &cookie).await;
    assert!(
        after == StatusCode::UNAUTHORIZED && elapsed.as_secs() < 30,
        "session must be dead within 30s, got {after} after {elapsed:?}"
    );

    // The user is disabled, not deleted: the row stays, permanently banned.
    // RFC 7644 §3.6: the deleted resource answers 404 from now on.
    let row =
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, "deprovision@acme.test")
            .await
            .unwrap()
            .expect("deprovisioned user row must survive (audit trail)");
    assert_eq!(row.banned, Some(true), "deprovisioning bans the user");
    assert!(row.ban_expires.is_none(), "the ban has no expiry");
    let (status, _, got) = scim_call(&state, "GET", &format!("/scim/v2/Users/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a deprovisioned user is gone: {got}");
}

/// The guards around deprovisioning: platform admins, the organization
/// owner, users outside the provider organization and unknown ids are all
/// refused (403/404), and an unbound provider fails closed.
#[tokio::test]
async fn scim_conformance_delete_user_guards() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;

    // Platform admin user (role "admin" on the user row).
    let admin = add_user(&state, "platform-admin@acme.test").await;
    let mut a: oxploy_infra::db::entities::user::ActiveModel =
        oxploy_infra::db::services::auth::find_user_by_id(&state.db, &admin)
            .await
            .unwrap()
            .unwrap()
            .into();
    a.role = Set("admin".to_owned());
    a.update(&state.db).await.unwrap();
    add_member(&state, "org-acme", &admin, "member").await;
    let (status, _, _) =
        scim_call(&state, "DELETE", &format!("/scim/v2/Users/{admin}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "platform admins are not SCIM-deletable");

    // The organization owner (member row exists, is org owner).
    let owner_id = oxploy_infra::db::entities::organization::Entity::find_by_id("org-acme")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap()
        .owner_id;
    add_member(&state, "org-acme", &owner_id, "owner").await;
    let (status, _, _) =
        scim_call(&state, "DELETE", &format!("/scim/v2/Users/{owner_id}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the org owner is not SCIM-deletable");

    // Cross-tenant member.
    let bob = oxploy_infra::db::services::auth::find_user_by_email(&state.db, "bob@globex.test")
        .await
        .unwrap()
        .unwrap();
    let (status, _, _) =
        scim_call(&state, "DELETE", &format!("/scim/v2/Users/{}", bob.id), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "cross-tenant delete refused");

    // Unknown id.
    let (status, _, _) = scim_call(&state, "DELETE", "/scim/v2/Users/no-such-user", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Unbound provider fails closed on delete too.
    let unbound = AppState::new_test(create_test_db_core().await);
    let owner = add_user(&unbound, "owner2@platform.test").await;
    add_org(&unbound, "org2", &owner).await;
    let victim = add_user(&unbound, "victim@nowhere.test").await;
    add_provider(&unbound, None).await;
    let (status, _, _) =
        scim_call(&unbound, "DELETE", &format!("/scim/v2/Users/{victim}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an unbound SCIM token must not deprovision");
}

// ---------------------------------------------------------------------------
// Groups mapped to roles (RFC 7643 §4.2 + this server's role mapping)
// ---------------------------------------------------------------------------

/// The mapping: each grantable organization role (member, admin — owner is
/// transfer-only) is a SCIM Group; members are the organization's member
/// rows holding that role. Listing is org-scoped and paginated, and an
/// unbound provider fails closed.
#[tokio::test]
async fn scim_conformance_groups_list_maps_roles() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;
    let (status, _, body) = scim_call(&state, "GET", "/scim/v2/Groups", None).await;

    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["schemas"][0], json!(LIST_SCHEMA), "body: {body}");
    let groups = body["Resources"].as_array().expect("Resources array");
    let by_name = |g: &Value| g["displayName"].as_str().unwrap().to_owned();
    let mut names: Vec<String> = groups.iter().map(|g| by_name(g)).collect();
    names.sort();
    assert_eq!(names, vec!["admin".to_owned(), "member".to_owned()], "body: {body}");
    for g in groups {
        assert_eq!(g["schemas"][0], json!(GROUP_SCHEMA));
        assert!(g["id"].is_string());
        assert!(g["members"].is_array(), "members must be an array: {g}");
        for m in g["members"].as_array().unwrap() {
            assert!(m["value"].is_string(), "member entries carry the user id: {m}");
        }
    }
    // member group holds the 2 plain members; admin group holds orgadmin.
    let member_group = groups.iter().find(|g| g["displayName"] == json!("member")).unwrap().clone();
    assert_eq!(member_group["members"].as_array().unwrap().len(), 2);
    let admin_group = groups.iter().find(|g| g["displayName"] == json!("admin")).unwrap().clone();
    assert_eq!(admin_group["members"].as_array().unwrap().len(), 1);

    // Pagination applies to Groups exactly as to Users (§3.4.2.4).
    let (_, _, paged) = scim_call(&state, "GET", "/scim/v2/Groups?count=1", None).await;
    assert_eq!(paged["totalResults"], json!(2));
    assert_eq!(paged["itemsPerPage"], json!(1));
    assert_eq!(paged["Resources"].as_array().unwrap().len(), 1);

    // Unbound provider: fail closed.
    let unbound = AppState::new_test(create_test_db_core().await);
    add_provider(&unbound, None).await;
    let (status, _, _) = scim_call(&unbound, "GET", "/scim/v2/Groups", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// `GET /Groups/{id}` returns the group; unknown or non-grantable ids are
/// 404. DELETE is refused honestly (400): groups are the platform's roles
/// and cannot be deleted — membership is managed with PATCH (D-13).
#[tokio::test]
async fn scim_conformance_group_get_and_delete_refused() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;

    let (status, _, body) = scim_call(&state, "GET", "/scim/v2/Groups/admin", None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["schemas"][0], json!(GROUP_SCHEMA));
    assert_eq!(body["displayName"], json!("admin"));

    let (status, _, _) = scim_call(&state, "GET", "/scim/v2/Groups/owner", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "owner is not grantable via SCIM");
    let (status, _, _) = scim_call(&state, "GET", "/scim/v2/Groups/nonsense", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = scim_call(&state, "DELETE", "/scim/v2/Groups/admin", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "role groups cannot be deleted");
}

/// `POST /Groups` (RFC 7644 §3.3) with a grantable displayName creates the
/// membership: listed members land in the organization holding that role.
/// A displayName outside the grantable roles is a 400 — this server maps
/// Groups to the platform's closed role set and never fakes success.
#[tokio::test]
async fn scim_conformance_group_create_assigns_roles() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;
    let hire = add_user(&state, "hire@acme.test").await;

    let (status, location, body) = scim_call(
        &state,
        "POST",
        "/scim/v2/Groups",
        Some(&format!(r#"{{"displayName":"admin","members":[{{"value":"{hire}"}}]}}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["schemas"][0], json!(GROUP_SCHEMA));
    assert_eq!(body["displayName"], json!("admin"));
    let location = location.expect("201 must carry Location");
    assert!(location.contains("/scim/v2/Groups/"), "Location: {location}");
    assert_eq!(
        member_role(&state.db, "org-acme", &hire).await.as_deref(),
        Some("admin"),
        "group membership must set the organization role"
    );

    // The group listing reflects it.
    let (_, _, listed) = scim_call(&state, "GET", "/scim/v2/Groups/admin", None).await;
    let values: Vec<&str> = listed["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["value"].as_str().unwrap())
        .collect();
    assert!(values.contains(&hire.as_str()), "members: {values:?}");

    // Unknown member id: 404, nothing applied.
    let (status, _, _) = scim_call(
        &state,
        "POST",
        "/scim/v2/Groups",
        Some(r#"{"displayName":"admin","members":[{"value":"no-such-user"}]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Non-grantable displayName: 400 (Groups map to the closed role set).
    let (status, _, body) =
        scim_call(&state, "POST", "/scim/v2/Groups", Some(r#"{"displayName":"developers"}"#)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(
        !body["detail"].as_str().unwrap_or_default().is_empty(),
        "the 400 must explain the mapping: {body}"
    );
}

/// `PATCH /Groups/{id}` (RFC 7644 §3.5.2) with the members subset:
/// `add` puts users in the role, `remove` takes them out (admin → back to
/// member; member → out of the organization). The org owner is guarded,
/// cross-tenant ids are 404, and other paths/ops are 400.
#[tokio::test]
async fn scim_conformance_group_patch_members() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(1).await;
    let hire = add_user(&state, "patchme@acme.test").await;

    // add → admin
    let (status, _, body) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/admin",
        Some(&format!(
            r#"{{"Operations":[{{"op":"add","path":"members","value":[{{"value":"{hire}"}}]}}]}}"#
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["displayName"], json!("admin"), "PATCH returns the updated group");
    assert_eq!(member_role(&state.db, "org-acme", &hire).await.as_deref(), Some("admin"));

    // remove from admin → back to member
    let (status, _, _) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/admin",
        Some(&format!(
            r#"{{"Operations":[{{"op":"remove","path":"members","value":[{{"value":"{hire}"}}]}}]}}"#
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(member_role(&state.db, "org-acme", &hire).await.as_deref(), Some("member"));

    // remove from member → out of the organization entirely
    let (status, _, _) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/member",
        Some(&format!(
            r#"{{"Operations":[{{"op":"Remove","path":"members","value":[{{"value":"{hire}"}}]}}]}}"#
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        member_role(&state.db, "org-acme", &hire).await.is_none(),
        "removing a user from the member group removes the membership"
    );

    // The org owner cannot be moved by SCIM.
    let owner_id = oxploy_infra::db::entities::organization::Entity::find_by_id("org-acme")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap()
        .owner_id;
    let (status, _, _) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/admin",
        Some(&format!(
            r#"{{"Operations":[{{"op":"add","path":"members","value":[{{"value":"{owner_id}"}}]}}]}}"#
        )),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the org owner's role is not SCIM-settable");

    // Cross-tenant user id: 404 (globex member).
    let bob = oxploy_infra::db::services::auth::find_user_by_email(&state.db, "bob@globex.test")
        .await
        .unwrap()
        .unwrap();
    let (status, _, _) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/admin",
        Some(&format!(
            r#"{{"Operations":[{{"op":"add","path":"members","value":[{{"value":"{}"}}]}}]}}"#,
            bob.id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant member ids are not found");

    // Unsupported op/path: honest 400s, never a fake success.
    for bad in [
        r#"{"Operations":[{"op":"replace","path":"displayName","value":"x"}]}"#,
        r#"{"Operations":[{"op":"add","path":"displayName","value":"x"}]}"#,
        r#"{"Operations":[{"op":"add","value":[]}]}"#,
    ] {
        let (status, _, _) = scim_call(&state, "PATCH", "/scim/v2/Groups/admin", Some(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "must refuse: {bad}");
    }

    // Unknown group: 404.
    let (status, _, _) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/developers",
        Some(r#"{"Operations":[{"op":"add","path":"members","value":[]}]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// Group membership changes are atomic (the handlers' own stated invariant)
// ---------------------------------------------------------------------------

/// The user id behind `email` (the fixtures create users by email).
async fn user_id(state: &AppState, email: &str) -> String {
    oxploy_infra::db::services::auth::find_user_by_email(&state.db, email)
        .await
        .unwrap()
        .unwrap()
        .id
}

/// Install a BEFORE UPDATE trigger on `member` that makes any row update
/// for `boom_user_id` fail at the database level. This is the mid-apply
/// failure the atomicity tests inject: statements for earlier members in
/// the same request have already run when the trigger fires.
async fn install_boom_on_member_update(state: &AppState, boom_user_id: &str) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "CREATE FUNCTION scim_boom_update() RETURNS trigger LANGUAGE plpgsql AS $fn$ \
                 BEGIN IF NEW.user_id = '{boom_user_id}' THEN \
                 RAISE EXCEPTION 'injected mid-apply failure'; END IF; RETURN NEW; END $fn$"
            ),
        ))
        .await
        .unwrap();
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER scim_boom_update BEFORE UPDATE ON member \
             FOR EACH ROW EXECUTE FUNCTION scim_boom_update()"
                .to_owned(),
        ))
        .await
        .unwrap();
}

/// Same injection for the membership DELETE path (leaving the member group).
async fn install_boom_on_member_delete(state: &AppState, boom_user_id: &str) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "CREATE FUNCTION scim_boom_delete() RETURNS trigger LANGUAGE plpgsql AS $fn$ \
                 BEGIN IF OLD.user_id = '{boom_user_id}' THEN \
                 RAISE EXCEPTION 'injected mid-apply failure'; END IF; RETURN OLD; END $fn$"
            ),
        ))
        .await
        .unwrap();
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER scim_boom_delete BEFORE DELETE ON member \
             FOR EACH ROW EXECUTE FUNCTION scim_boom_delete()"
                .to_owned(),
        ))
        .await
        .unwrap();
}

/// The invariant `scim_create_group` states ("nothing is applied unless
/// everything resolves") must hold for application, not only validation:
/// when the database fails on the SECOND member of a create, the FIRST
/// member's promotion must be rolled back, not left committed — a
/// half-applied group create is exactly the corrupted role state the
/// handler refuses partial patches for.
#[tokio::test]
async fn scim_group_create_applies_all_or_nothing_when_the_db_fails_midway() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;
    let first = user_id(&state, "member0@acme.test").await;
    let boom = user_id(&state, "member1@acme.test").await;
    install_boom_on_member_update(&state, &boom).await;

    let (status, _, body) = scim_call(
        &state,
        "POST",
        "/scim/v2/Groups",
        Some(&format!(
            r#"{{"displayName":"admin","members":[{{"value":"{first}"}},{{"value":"{boom}"}}]}}"#
        )),
    )
    .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
    assert_eq!(
        member_role(&state.db, "org-acme", &first).await.as_deref(),
        Some("member"),
        "a failed group create must not leave the first member promoted"
    );
    assert_eq!(
        member_role(&state.db, "org-acme", &boom).await.as_deref(),
        Some("member"),
        "the failing member must keep their role too"
    );
}

/// Same invariant for `PATCH /Groups/{id}` add: the apply loop moves one
/// user at a time, so a database failure on the second user must roll the
/// first user's promotion back — some users admin and others not is a
/// partially applied patch.
#[tokio::test]
async fn scim_group_patch_add_applies_all_or_nothing_when_the_db_fails_midway() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;
    let first = user_id(&state, "member0@acme.test").await;
    let boom = user_id(&state, "member1@acme.test").await;
    install_boom_on_member_update(&state, &boom).await;

    let (status, _, body) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/admin",
        Some(&format!(
            r#"{{"Operations":[{{"op":"add","path":"members","value":[{{"value":"{first}"}},{{"value":"{boom}"}}]}}]}}"#
        )),
    )
    .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
    assert_eq!(
        member_role(&state.db, "org-acme", &first).await.as_deref(),
        Some("member"),
        "a failed PATCH must not leave the first user promoted"
    );
    assert_eq!(
        member_role(&state.db, "org-acme", &boom).await.as_deref(),
        Some("member"),
        "the failing user must keep their role too"
    );
}

/// Same invariant for the removal path (leaving the member group deletes
/// the membership row): a failure on the second removal must leave the
/// first user's membership intact.
#[tokio::test]
async fn scim_group_patch_remove_applies_all_or_nothing_when_the_db_fails_midway() {
    if skip_without_database().await {
        return;
    }
    let state = conformance_state(2).await;
    let first = user_id(&state, "member0@acme.test").await;
    let boom = user_id(&state, "member1@acme.test").await;
    install_boom_on_member_delete(&state, &boom).await;

    let (status, _, body) = scim_call(
        &state,
        "PATCH",
        "/scim/v2/Groups/member",
        Some(&format!(
            r#"{{"Operations":[{{"op":"remove","path":"members","value":[{{"value":"{first}"}},{{"value":"{boom}"}}]}}]}}"#
        )),
    )
    .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
    assert_eq!(
        member_role(&state.db, "org-acme", &first).await.as_deref(),
        Some("member"),
        "a failed removal must not leave the first user out of the organization"
    );
    assert_eq!(
        member_role(&state.db, "org-acme", &boom).await.as_deref(),
        Some("member"),
        "the failing user must keep their membership"
    );
}

// ---------------------------------------------------------------------------
// Provider tokens are hashed (admin surface, this step's Do text)
// ---------------------------------------------------------------------------

/// A provider created through the admin API returns its bearer token once;
/// the row stores only the SHA-256 hash, and the plaintext token
/// authenticates on the protocol surface. (Red-first for P14.S07: the
/// handler used to store the plaintext, so admin-created tokens never
/// matched the hashed lookup.)
#[tokio::test]
async fn scim_conformance_provider_token_is_hashed_and_works() {
    use oxploy_infra::db::entities::scim_provider;
    if skip_without_database().await {
        return;
    }

    let state = AppState::new_test(create_test_db_core().await);
    // Platform admin + live session (same fixture shape as
    // no_cloud_gate_tests).
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("conf-admin-user".to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@scim-conf.test".to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set("admin".to_string()),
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
        trusted_origins: Set(None),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    }
    .insert(&state.db)
    .await
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("conf-admin-session".to_string()),
        user_id: Set("conf-admin-user".to_string()),
        token: Set(oxploy_auth::hash_session_token("admin-session-conf")),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let owner = add_user(&state, "owner3@platform.test").await;
    add_org(&state, "org-conf", &owner).await;

    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/scim/providers")
        .header("content-type", "application/json")
        .header("cookie", "__Host-oxploy_session=admin-session-conf")
        .body(Body::from(r#"{"provider_id":"okta-conf","organization_id":"org-conf"}"#))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED, "creating a provider answers 201");
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let created: Value = serde_json::from_slice(&bytes).unwrap();
    let token = created["scim_token"].as_str().expect("token shown once at creation").to_owned();

    // The stored column is the hash, never the plaintext.
    let row = scim_provider::Entity::find()
        .filter(scim_provider::Column::ProviderId.eq("okta-conf"))
        .one(&state.db)
        .await
        .unwrap()
        .expect("provider row");
    assert_ne!(row.scim_token, token, "the plaintext token must never be stored");
    assert_eq!(row.scim_token, oxploy_auth::hash_session_token(&token));

    // And the plaintext works on the protocol surface.
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let req = Request::builder()
        .method("GET")
        .uri("/scim/v2/Users")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "admin-created token must authenticate");
}
