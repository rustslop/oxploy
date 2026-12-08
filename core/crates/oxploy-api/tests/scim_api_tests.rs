#![allow(clippy::unwrap_used, clippy::expect_used)]
//! SCIM 2.0 provisioning handler tests (IAM-020, RFC 7644 §3.3).
//!
//! These run in the default build: the cloud gate is gone (IAM-025 /
//! P14.S02), so the SCIM router ships to everyone. Run with:
//! `cargo test -p oxploy-api scim_`

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const SCIM_TOKEN: &str = "scim-bearer-token-for-api-tests";

/// A state with one unbound SCIM provider whose bearer token is
/// [`SCIM_TOKEN`].
async fn scim_state() -> AppState {
    let state = AppState::new_test(create_test_db_core().await);
    add_provider(&state, None).await;
    state
}

/// A state with one SCIM provider bound to org-acme (the org exists, with
/// an owner): the fixture every happy-path create test must use now that
/// creation fails closed for unbound providers.
async fn bound_scim_state() -> AppState {
    let state = AppState::new_test(create_test_db_core().await);
    let owner = add_user(&state, "owner@acme.test").await;
    add_org(&state, "org-acme", &owner).await;
    add_provider(&state, Some("org-acme")).await;
    state
}

/// Insert the SCIM provider row for [`SCIM_TOKEN`], bound to
/// `organization_id` (which must already exist when `Some`).
async fn add_provider(state: &AppState, organization_id: Option<&str>) {
    oxploy_infra::db::entities::scim_provider::ActiveModel {
        id: Set("test-scim-provider-id".to_string()),
        provider_id: Set("okta".to_string()),
        scim_token: Set(oxploy_auth::hash_session_token(SCIM_TOKEN)),
        organization_id: Set(organization_id.map(str::to_owned)),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

/// POST /scim/v2/Users with the provider bearer token; returns
/// (status, Location header, parsed body).
async fn post_user(state: &AppState, body: &str) -> (StatusCode, Option<String>, Value) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/scim/v2/Users")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {SCIM_TOKEN}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let location =
        resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, location, json)
}

async fn find_user_by_email(
    db: &sea_orm::DatabaseConnection,
    email: &str,
) -> oxploy_infra::db::entities::user::Model {
    oxploy_infra::db::services::auth::find_user_by_email(db, email)
        .await
        .unwrap()
        .expect("provisioned user must exist")
}

/// RFC 7644 §3.3: the `201` body is the created resource. A user created
/// with `"active": false` is persisted banned, so the response must report
/// `active: false` — an IdP reconciling on the reply would otherwise see an
/// active user that is actually banned (audit finding, scim.rs `create_user`
/// serialized the stale pre-ban model).
#[tokio::test]
async fn scim_create_user_with_active_false_answers_201_with_active_false() {
    if skip_without_database().await {
        return;
    }
    let state = bound_scim_state().await;
    let (status, location, body) =
        post_user(&state, r#"{"userName":"inactive@acme.com","active":false}"#).await;

    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["userName"], json!("inactive@acme.com"), "body: {body}");
    assert_eq!(body["active"], json!(false), "201 must reflect the banned state: {body}");
    assert_eq!(body["schemas"][0], json!("urn:ietf:params:scim:schemas:core:2.0:User"));
    let location = location.expect("201 must carry a Location header (RFC 7644 §3.3)");
    assert!(
        location.contains("/scim/v2/Users/"),
        "Location must point at the created User: {location}"
    );

    // The persistence side of the contract: the row really is banned, and
    // the id the Location points at is the row's id.
    let user = find_user_by_email(&state.db, "inactive@acme.com").await;
    assert_eq!(user.banned, Some(true), "the user must be persisted banned");
    assert!(
        location.ends_with(&user.id),
        "Location {location} must end with the user id {}",
        user.id
    );
}

/// The default path: no `active` (or `active: true`) provisions an unbanned
/// user and the `201` reports `active: true`.
#[tokio::test]
async fn scim_create_user_without_active_defaults_to_active() {
    if skip_without_database().await {
        return;
    }
    let state = bound_scim_state().await;
    let (status, _location, body) = post_user(&state, r#"{"userName":"live@acme.com"}"#).await;

    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["active"], json!(true), "body: {body}");

    let user = find_user_by_email(&state.db, "live@acme.com").await;
    assert_ne!(user.banned, Some(true), "user must not be banned");
}

/// Final-audit bug: `scim_create_user` accepted ANY `userName` with no
/// format or length validation — an empty string or a megabyte-long value
/// was written verbatim into `user.email`, which the admin-side
/// registration flow (`RegisterRequest`: `#[garde(email, length(min = 1,
/// max = 255))]`) refuses. `userName` IS the account's email here
/// (`scim_user_from` maps it back), so the same rule must hold on the SCIM
/// side: a 400 before anything is written, never a garbage `user.email`
/// row.
#[tokio::test]
async fn scim_create_user_with_empty_user_name_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let state = bound_scim_state().await;
    let (status, _location, body) = post_user(&state, r#"{"userName":""}"#).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert_eq!(
        oxploy_infra::db::services::auth::count_users(&state.db).await.unwrap(),
        1,
        "only the fixture owner may exist — no row for an empty userName"
    );
}

/// The length half of the same rule: a value far past the 255-character
/// cap (the audit's megabyte case) must be a 400 naming the bound, and no
/// row may be written.
#[tokio::test]
async fn scim_create_user_with_oversized_user_name_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let state = bound_scim_state().await;
    let huge = "a".repeat(10_000);
    let (status, _location, body) = post_user(&state, &format!(r#"{{"userName":"{huge}"}}"#)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(
        body["detail"].as_str().is_some_and(|d| d.contains("1-255")),
        "the 400 must name the length bound: {body}"
    );
    assert_eq!(
        oxploy_infra::db::services::auth::count_users(&state.db).await.unwrap(),
        1,
        "no row may be written for an oversized userName"
    );
}

/// The format half: a `userName` that is not an email address is refused
/// exactly as the admin-side registration refuses it — the column it lands
/// in is `user.email`.
#[tokio::test]
async fn scim_create_user_with_non_email_user_name_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let state = bound_scim_state().await;
    let (status, _location, body) = post_user(&state, r#"{"userName":"not-an-email"}"#).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(
        body["detail"].as_str().is_some_and(|d| d.contains("email")),
        "the 400 must say the value must be an email address: {body}"
    );
    assert!(
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, "not-an-email")
            .await
            .unwrap()
            .is_none(),
        "no user row may carry a non-email userName"
    );
}

/// Install a BEFORE INSERT trigger on `member` that makes every
/// membership insert fail at the database level — the same mid-apply
/// injection technique the conformance suite uses for the group
/// atomicity tests, aimed here at the second statement of
/// `scim_create_user`.
async fn install_boom_on_member_insert(state: &AppState) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE FUNCTION scim_boom_insert() RETURNS trigger LANGUAGE plpgsql AS $fn$ \
             BEGIN RAISE EXCEPTION 'injected membership failure'; END $fn$"
                .to_owned(),
        ))
        .await
        .unwrap();
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER scim_boom_insert BEFORE INSERT ON member \
             FOR EACH ROW EXECUTE FUNCTION scim_boom_insert()"
                .to_owned(),
        ))
        .await
        .unwrap();
}

/// Remove the injected membership failure so a later request in the same
/// test can succeed.
async fn drop_boom_on_member_insert(state: &AppState) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "DROP TRIGGER scim_boom_insert ON member".to_owned(),
        ))
        .await
        .unwrap();
}

/// Final-audit bug: SCIM user creation was not atomic — `create_user`
/// committed, then `insert_member_row` ran outside any transaction, so a
/// failed membership insert stranded a user row with no member row. The
/// IdP could never recover on its own: re-creating hits the 409 (the
/// email already exists), `GET /Users` cannot see the user (the list is
/// member-scoped), and `DELETE /Users/{id}` answers 403 (the in-org
/// check needs the missing member row) — the account is permanently
/// wedged via SCIM. The create must be all-or-nothing: a database
/// failure on the membership insert rolls the user row back too, and
/// the retry after the failure is a fresh 201.
#[tokio::test]
async fn scim_create_user_rolls_the_user_back_when_the_membership_insert_fails() {
    use oxploy_infra::db::entities::member;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    if skip_without_database().await {
        return;
    }

    let state = bound_scim_state().await;
    install_boom_on_member_insert(&state).await;

    let (status, _location, body) = post_user(&state, r#"{"userName":"stranded@acme.com"}"#).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
    assert!(
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, "stranded@acme.com")
            .await
            .unwrap()
            .is_none(),
        "a failed membership insert must not strand the user row"
    );

    // The wedged state's clearest symptom, exercised directly: once the
    // failure is gone the same POST must be a fresh 201 — the orphaned
    // email used to force a 409 on this retry.
    drop_boom_on_member_insert(&state).await;
    let (status, _location, body) = post_user(&state, r#"{"userName":"stranded@acme.com"}"#).await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");

    let user = find_user_by_email(&state.db, "stranded@acme.com").await;
    let member_row = member::Entity::find()
        .filter(member::Column::OrganizationId.eq("org-acme"))
        .filter(member::Column::UserId.eq(&user.id))
        .one(&state.db)
        .await
        .unwrap();
    assert!(member_row.is_some(), "the retry must leave a real membership");
}

/// The bearer gate: without a valid SCIM token the protocol surface is
/// closed (this is what makes the provider-token lookup part of the
/// contract under test, not a precondition assumed).
#[tokio::test]
async fn scim_create_user_without_token_is_unauthorized() {
    if skip_without_database().await {
        return;
    }
    let state = scim_state().await;
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let req = Request::builder()
        .method("POST")
        .uri("/scim/v2/Users")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"userName":"x@acme.com"}"#))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// The create side of the fail-closed rule that list and delete already
/// enforce (audit 1): a provider with no organization bound must not
/// provision users either — the created row would sit in no organization
/// at all (membership is left to other endpoints), so an unscoped token
/// would be a platform-wide provisioning primitive.
#[tokio::test]
async fn scim_create_user_without_organization_bound_fails_closed() {
    if skip_without_database().await {
        return;
    }
    let state = scim_state().await;
    let (status, _location, body) = post_user(&state, r#"{"userName":"ghost@acme.test"}"#).await;

    assert_eq!(status, StatusCode::FORBIDDEN, "body: {body}");
    let created =
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, "ghost@acme.test")
            .await
            .unwrap();
    assert!(created.is_none(), "fail-closed must not provision the user");
}

// ---------------------------------------------------------------------------
// GET /scim/v2/Users — organization scoping (audit 1)
// ---------------------------------------------------------------------------

/// GET /scim/v2/Users with the provider bearer token and an optional raw
/// (not yet encoded) `filter`; returns (status, parsed body).
async fn list_users(state: &AppState, filter: Option<&str>) -> (StatusCode, Value) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let uri = filter.map_or_else(
        || "/scim/v2/Users".to_owned(),
        |f| format!("/scim/v2/Users?{}", serde_urlencoded::to_string([("filter", f)]).unwrap()),
    );
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {SCIM_TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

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

async fn add_member(state: &AppState, org_id: &str, user_id: &str) {
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set(format!("member-{org_id}-{user_id}")),
        organization_id: Set(org_id.to_owned()),
        user_id: Set(user_id.to_owned()),
        role: Set("member".to_owned()),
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

/// Two tenants (acme, globex) sharing one platform: an owner who owns both
/// orgs but sits in no member row, one member per org, and one user with no
/// membership at all. The provider token is bound to acme.
async fn two_tenant_state() -> AppState {
    let state = AppState::new_test(create_test_db_core().await);
    let owner = add_user(&state, "owner@platform.test").await;
    add_org(&state, "org-acme", &owner).await;
    add_org(&state, "org-globex", &owner).await;
    let alice = add_user(&state, "alice@acme.test").await;
    let bob = add_user(&state, "bob@globex.test").await;
    add_user(&state, "orphan@nowhere.test").await;
    add_member(&state, "org-acme", &alice).await;
    add_member(&state, "org-globex", &bob).await;
    add_provider(&state, Some("org-acme")).await;
    state
}

/// The audit-1 bug: an org-bound provider token listed every user on the
/// platform, so one tenant's token enumerated every other tenant's user
/// emails and ids. The listing must contain only members of the provider
/// organization.
#[tokio::test]
async fn scim_list_users_returns_only_the_provider_organization_members() {
    if skip_without_database().await {
        return;
    }
    let state = two_tenant_state().await;
    let (status, body) = list_users(&state, None).await;

    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["totalResults"], json!(1), "body: {body}");
    assert_eq!(
        body["Resources"].as_array().expect("Resources must be an array").len(),
        1,
        "body: {body}"
    );
    assert_eq!(body["Resources"][0]["userName"], json!("alice@acme.test"), "body: {body}");
}

/// The `userName eq` filter narrows inside the organization, never across
/// it: asking for the other tenant's user by exact email must answer an
/// empty set, not that user.
#[tokio::test]
async fn scim_list_users_filter_cannot_reach_users_outside_the_organization() {
    if skip_without_database().await {
        return;
    }
    let state = two_tenant_state().await;

    let (_, body) = list_users(&state, Some(r#"userName eq "bob@globex.test""#)).await;
    assert_eq!(body["totalResults"], json!(0), "body: {body}");
    assert!(body["Resources"].as_array().is_none_or(|r| r.is_empty()), "body: {body}");

    let (_, body) = list_users(&state, Some(r#"userName eq "alice@acme.test""#)).await;
    assert_eq!(body["totalResults"], json!(1), "body: {body}");
    assert_eq!(body["Resources"][0]["userName"], json!("alice@acme.test"));
}

/// An unbound provider fails closed on listing, exactly as it does on
/// delete: without an organization the token must not be a platform-wide
/// user enumeration primitive.
#[tokio::test]
async fn scim_list_users_without_organization_bound_fails_closed() {
    if skip_without_database().await {
        return;
    }
    let state = scim_state().await;
    add_user(&state, "someone@acme.test").await;
    let (status, body) = list_users(&state, None).await;

    assert_eq!(status, StatusCode::FORBIDDEN, "body: {body}");
}
