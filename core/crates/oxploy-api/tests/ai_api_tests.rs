#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! AI provider settings tests (PLT-016, P16.S05).
//!
//! Proves the two acceptance lines of the step:
//! 1. A custom OpenAI-compatible endpoint works against a fake server
//!    (custom providers are saved, the endpoint is called with the stored —
//!    decrypted — API key, and results come back).
//! 2. With no provider set (enabled), nothing is sent: the AI endpoints
//!    answer an error and the fake server records zero requests.
//!
//! Also proves the step's other requirements: API keys are encrypted at
//! rest, new providers are off by default, and a non-empty custom provider
//! list acts as an allow-list for provider URLs (upstream
//! `ai.saveCustomProviders` / `saveAiSettings` behaviour).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    EntityTrait, QueryFilter, Set, Statement, TransactionTrait,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const ADMIN_TOKEN: &str = "test-session-token-for-ai-tests";
const MEMBER_TOKEN: &str = "test-session-token-for-ai-member";
const MEMBER2_TOKEN: &str = "test-session-token-for-ai-member2";

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

async fn insert_user(db: &DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set(role.to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(email.to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set(role.to_string()),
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
    .insert(db)
    .await
    .unwrap();
}

async fn insert_session(db: &DatabaseConnection, id: &str, user_id: &str, token: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(id.to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(oxploy_auth::hash_session_token(token)),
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
    .insert(db)
    .await
    .unwrap();
}

/// Seed an admin and a plain member, both with live sessions.
async fn setup_users(db: &DatabaseConnection) {
    insert_user(db, "ai-admin-user", "admin@ai.test", "admin").await;
    insert_session(db, "ai-admin-session", "ai-admin-user", ADMIN_TOKEN).await;
    insert_user(db, "ai-member-user", "member@ai.test", "member").await;
    insert_session(db, "ai-member-session", "ai-member-user", MEMBER_TOKEN).await;
}

async fn ai_state() -> AppState {
    let db = create_test_db_core().await;
    setup_users(&db).await;
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: "/tmp".into(), ..AppConfig::default() });
    state
}

/// Create an organization through the API and return its id.
async fn new_organization(state: &AppState, name: &str) -> String {
    let (status, org) = send(
        state,
        "POST",
        "/organizations",
        Some(json!({"name": name, "owner_id": "ai-admin-user"})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    org["id"].as_str().unwrap().to_owned()
}

fn app(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-oxploy_session={token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({ "_raw": text, "_note": "body was not JSON" }));
    (status, value)
}

async fn call(state: &AppState, method: &str, uri: &str) -> (StatusCode, Value) {
    send(state, method, uri, None, Some(ADMIN_TOKEN)).await
}

async fn call_json(state: &AppState, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send(state, method, uri, Some(body), Some(ADMIN_TOKEN)).await
}

/// The raw `ai` row as stored — proves what is at rest, not what the API echoes.
async fn raw_ai_row(db: &DatabaseConnection, id: &str) -> oxploy_infra::db::entities::ai::Model {
    oxploy_infra::db::entities::ai::Entity::find()
        .filter(oxploy_infra::db::entities::ai::Column::AiId.eq(id))
        .one(db)
        .await
        .unwrap()
        .expect("ai row exists")
}

// ---------------------------------------------------------------------------
// Fake OpenAI-compatible server
// ---------------------------------------------------------------------------

/// One request the fake provider received.
#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

/// A tiny OpenAI-compatible HTTP server: serves `GET {base}/models` and
/// `POST {base}/chat/completions`, records every request it sees.
struct FakeOpenAi {
    hits: Arc<Mutex<Vec<Recorded>>>,
    port: u16,
}

impl FakeOpenAi {
    /// Start the server on a random loopback port.
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let server_hits = Arc::clone(&hits);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let hits = Arc::clone(&server_hits);
                tokio::spawn(async move {
                    if let Err(e) = serve(stream, hits).await {
                        panic!("fake AI server error: {e}");
                    }
                });
            }
        });
        Self { hits, port }
    }

    /// Base URL of the provider, with a `/v1` path prefix like OpenAI's API.
    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    async fn recorded(&self) -> Vec<Recorded> {
        self.hits.lock().await.clone()
    }
}

/// Read one HTTP request, record it, answer like an OpenAI-compatible API.
async fn serve(mut stream: TcpStream, hits: Arc<Mutex<Vec<Recorded>>>) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    // Read until the full request (headers + content-length body) arrived.
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
        let len = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if buf.len() >= header_end + 4 + len {
            break;
        }
    }
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let body = String::from_utf8_lossy(&buf[header_end + 4..]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let authorization = lines
        .find(|l| l.to_lowercase().starts_with("authorization:"))
        .and_then(|l| l.split(':').nth(1))
        .map(|v| v.trim().to_owned());

    hits.lock().await.push(Recorded {
        method: method.clone(),
        path: path.clone(),
        authorization,
        body,
    });

    let payload = match (method.as_str(), path.as_str()) {
        ("GET", "/v1/models") => json!({"data": [{"id": "fake-model"}]}).to_string(),
        ("POST", "/v1/chat/completions") => {
            json!({"choices": [{"message": {"content": "the analysis"}}]}).to_string()
        }
        _ => json!({"error": "not found"}).to_string(),
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Acceptance: "A custom OpenAI-compatible endpoint works against a fake
/// server." Custom providers are saved (admin-only), the provider URL must
/// come from that list, the API key is stored encrypted but reaches the
/// endpoint decrypted, and the enabled list reports the provider.
#[tokio::test]
async fn ai_custom_endpoint_works_against_fake_server() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let fake = FakeOpenAi::start().await;
    let org = new_organization(&state, "AI Org").await;

    // Members cannot rewrite the org's provider allow-list.
    let (status, body) = send(
        &state,
        "PUT",
        "/ai/custom-providers",
        Some(json!({
            "organization_id": org,
            "providers": [{"name": "FakeAI", "api_url": fake.base_url()}]
        })),
        Some(MEMBER_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // The admin saves the custom provider (upstream ai.saveCustomProviders).
    let (status, body) = call_json(
        &state,
        "PUT",
        "/ai/custom-providers",
        json!({
            "organization_id": org,
            "providers": [{"name": "FakeAI", "api_url": fake.base_url()}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // It is persisted and read back (upstream ai.getCustomProviders).
    let (status, body) =
        call(&state, "GET", &format!("/ai/custom-providers?organization_id={org}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"providers": [{"name": "FakeAI", "api_url": fake.base_url()}]}));

    // An AI setting is created against that endpoint. A trailing slash must
    // not defeat the allow-list comparison (upstream normalizeApiUrl).
    let (status, created) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Fake provider",
            "api_url": format!("{}/", fake.base_url()),
            "api_key": "sk-fake-123",
            "model": "fake-model",
            "organization_id": org,
            "is_enabled": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let ai_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["is_enabled"], json!(true));

    // The API key never appears in any response…
    assert!(created.get("api_key").is_none(), "response leaks api_key: {created}");

    // …and at rest it is encrypted, not plaintext.
    let row = raw_ai_row(&state.db, &ai_id).await;
    assert!(row.api_key.starts_with("enc:"), "stored key is plaintext: {}", row.api_key);
    assert_ne!(row.api_key, "sk-fake-123");

    // The enabled list (upstream ai.getEnabledProviders) carries id/name/model.
    let (status, enabled) = call(&state, "GET", "/ai/enabled").await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    assert_eq!(enabled, json!([{"id": ai_id, "name": "Fake provider", "model": "fake-model"}]));

    // Model listing goes through the fake endpoint with the decrypted key.
    let (status, models) = call(&state, "GET", &format!("/ai/models?ai_id={ai_id}")).await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(models, json!({"models": ["fake-model"]}));

    // Log analysis works end to end against the fake server.
    let (status, analysis) = call_json(
        &state,
        "POST",
        "/ai/analyze-logs",
        json!({"logs": "Error: build failed at step 3"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{analysis}");
    assert_eq!(analysis["summary"], json!("the analysis"));

    // The endpoint saw both calls, authorized with the stored key.
    let recorded = fake.recorded().await;
    assert_eq!(recorded.len(), 2, "fake server saw {recorded:?}");
    assert_eq!(recorded[0].method, "GET");
    assert_eq!(recorded[0].path, "/v1/models");
    assert_eq!(recorded[0].authorization.as_deref(), Some("Bearer sk-fake-123"));
    assert_eq!(recorded[1].method, "POST");
    assert_eq!(recorded[1].path, "/v1/chat/completions");
    assert_eq!(recorded[1].authorization.as_deref(), Some("Bearer sk-fake-123"));
    assert!(
        recorded[1].body.contains("build failed at step 3"),
        "logs were not forwarded: {}",
        recorded[1].body
    );

    // Rotating the key keeps it encrypted at rest and usable end to end.
    let (status, _) =
        call_json(&state, "PATCH", &format!("/ai/{ai_id}"), json!({"api_key": "sk-rotated-456"}))
            .await;
    assert_eq!(status, StatusCode::OK);
    let row = raw_ai_row(&state.db, &ai_id).await;
    assert!(row.api_key.starts_with("enc:"), "rotated key stored as plaintext: {}", row.api_key);
    let (status, models) = call(&state, "GET", &format!("/ai/models?ai_id={ai_id}")).await;
    assert_eq!(status, StatusCode::OK, "{models}");
    let recorded = fake.recorded().await;
    let last = recorded.last().unwrap();
    assert_eq!(last.authorization.as_deref(), Some("Bearer sk-rotated-456"), "{recorded:?}");
}

/// Acceptance: "With no provider set, nothing is sent." A configured but
/// disabled provider still routes nothing to its endpoint: the AI features
/// answer an error and the fake server records zero requests. New providers
/// are off by default, so the enabled list starts empty.
#[tokio::test]
async fn ai_no_enabled_provider_sends_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let fake = FakeOpenAi::start().await;
    let org = new_organization(&state, "Quiet Org").await;

    // No custom providers saved: any URL is allowed (allow-list is opt-in).
    let (status, created) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Not enabled",
            "api_url": fake.base_url(),
            "api_key": "sk-quiet",
            "model": "fake-model",
            "organization_id": org
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");

    // Off by default: is_enabled is false when the field is absent…
    assert_eq!(created["is_enabled"], json!(false), "{created}");

    // …so the enabled list is empty.
    let (status, enabled) = call(&state, "GET", "/ai/enabled").await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    assert_eq!(enabled, json!([]));

    // AI features refuse to run without an enabled provider…
    let (status, body) =
        call_json(&state, "POST", "/ai/analyze-logs", json!({"logs": "boom"})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    let (status, body) =
        call_json(&state, "POST", "/ai/suggest-variants", json!({"prompt": "a wiki"})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    // …and nothing left the machine: the endpoint saw zero requests.
    assert_eq!(fake.recorded().await.len(), 0, "requests were sent without an enabled provider");
}

/// Audit (final): the enabled gate must also hold when the caller names the
/// provider explicitly. `analyze-logs` and `suggest-variants` accept an
/// `ai_id`; a DISABLED provider's stored key must not be used to send
/// logs/prompts to its endpoint — upstream `analyzeLogs` throws
/// "AI provider is not enabled" for exactly this case, and the enabled list
/// is "exactly the set AI features may use". Model listing and connection
/// testing stay open to disabled providers: they are the admin's
/// verify-before-enable tools and send no user data.
#[tokio::test]
async fn ai_disabled_provider_rejects_explicit_ai_id() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let fake = FakeOpenAi::start().await;
    let org = new_organization(&state, "Gated Org").await;

    // A configured but disabled provider (off, as created).
    let (status, created) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Disabled",
            "api_url": fake.base_url(),
            "api_key": "sk-gated",
            "model": "fake-model",
            "organization_id": org
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["is_enabled"], json!(false), "{created}");
    let ai_id = created["id"].as_str().unwrap().to_owned();

    // Naming it explicitly must not bypass the gate: both features refuse
    // with the upstream message…
    let (status, body) = call_json(
        &state,
        "POST",
        "/ai/analyze-logs",
        json!({"logs": "secret build logs", "ai_id": ai_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("not enabled"), "wrong error: {body}");

    let (status, body) = call_json(
        &state,
        "POST",
        "/ai/suggest-variants",
        json!({"prompt": "a wiki", "ai_id": ai_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("not enabled"), "wrong error: {body}");

    // …and nothing left the machine with the disabled provider's key.
    assert_eq!(fake.recorded().await.len(), 0, "a disabled provider was contacted");

    // Enabling it opens the same explicit path — proving the rejection was
    // about the enabled flag, not about passing an ai_id at all.
    let (status, _) =
        call_json(&state, "PATCH", &format!("/ai/{ai_id}"), json!({"is_enabled": true})).await;
    assert_eq!(status, StatusCode::OK);
    let (status, analysis) = call_json(
        &state,
        "POST",
        "/ai/analyze-logs",
        json!({"logs": "build failed at step 3", "ai_id": ai_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{analysis}");
    assert_eq!(analysis["summary"], json!("the analysis"));
    let recorded = fake.recorded().await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].path, "/v1/chat/completions");
    assert_eq!(recorded[0].authorization.as_deref(), Some("Bearer sk-gated"));
    assert!(
        recorded[0].body.contains("build failed at step 3"),
        "logs were not forwarded: {}",
        recorded[0].body
    );
}

/// Insert a `member` row — the membership the org-invite flow creates.
async fn insert_member(db: &DatabaseConnection, org_id: &str, user_id: &str) {
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set(format!("member-{user_id}-{org_id}")),
        organization_id: Set(org_id.to_string()),
        user_id: Set(user_id.to_string()),
        role: Set("member".to_string()),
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
    .insert(db)
    .await
    .unwrap();
}

/// Audit (final 3): `GET /ai/custom-providers` took `organization_id` from
/// the query behind only the instance-wide Settings:Read gate, so any member
/// could enumerate EVERY organization's provider names and endpoint URLs
/// (which may be internal addresses) by supplying arbitrary org ids — while
/// writing the list is admin-only. The read must be organization-scoped:
/// a member may only read an organization they own or belong to (upstream
/// `ai.getCustomProviders` reads `ctx.session.activeOrganizationId`, never
/// client input); platform admins keep instance-wide access.
#[tokio::test]
async fn ai_custom_providers_read_is_org_scoped() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;

    // Org A belongs to the admin and holds a provider with an internal URL.
    let org_a = new_organization(&state, "Scoped Org A").await;
    let (status, body) = call_json(
        &state,
        "PUT",
        "/ai/custom-providers",
        json!({
            "organization_id": org_a,
            "providers": [{"name": "InternalAI", "api_url": "http://10.0.0.7:8000/v1"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A second member whose id is a real ULID — `AuthUser::user_id()` mints a
    // fresh random id when the stored user id does not parse as one
    // (extractors.rs `resolve_auth_context`), and owner/membership checks
    // compare against `user_id()`. Production ids are ULIDs (`generate_id`).
    let member2 = oxploy_domain::id::UserId::new().to_string();
    insert_user(&state.db, &member2, "member2@ai.test", "member").await;
    insert_session(&state.db, "ai-member2-session", &member2, MEMBER2_TOKEN).await;

    // Org B is owned by that member; org C has them as a plain member.
    let (status, org_b) = send(
        &state,
        "POST",
        "/organizations",
        Some(json!({"name": "Scoped Org B", "owner_id": member2})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org_b}");
    let org_b = org_b["id"].as_str().unwrap().to_owned();
    let org_c = new_organization(&state, "Scoped Org C").await;
    insert_member(&state.db, &org_c, &member2).await;

    // Reading an organization the member owns or belongs to still works…
    let (status, body) = send(
        &state,
        "GET",
        &format!("/ai/custom-providers?organization_id={org_b}"),
        None,
        Some(MEMBER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"providers": []}));
    let (status, body) = send(
        &state,
        "GET",
        &format!("/ai/custom-providers?organization_id={org_c}"),
        None,
        Some(MEMBER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // …but the admin's organization is refused — and its internal endpoint
    // URL is not disclosed anywhere in the response.
    let (status, body) = send(
        &state,
        "GET",
        &format!("/ai/custom-providers?organization_id={org_a}"),
        None,
        Some(MEMBER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(!body.to_string().contains("10.0.0.7"), "provider endpoint leaked: {body}");

    // An unknown organization id is refused too, not answered with a list.
    let (status, body) = send(
        &state,
        "GET",
        "/ai/custom-providers?organization_id=org-does-not-exist",
        None,
        Some(MEMBER2_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // The admin keeps instance-wide read (the settings UI relies on it).
    let (status, body) =
        call(&state, "GET", &format!("/ai/custom-providers?organization_id={org_a}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["providers"][0]["api_url"], json!("http://10.0.0.7:8000/v1"));
}

/// Audit (final): the docs promise "the API key is encrypted before it is
/// stored" — but when `OXPLOY_DATA_KEY` is unset or malformed the state has
/// no key and `crypto::encrypt_value(None, ..)` returned the plaintext
/// unchanged, so the key was silently stored unencrypted (this harness
/// always injected a key, hiding the gap). Without a key the write must be
/// refused loudly instead: nothing lands in the `ai` table, the error names
/// `OXPLOY_DATA_KEY`, and an existing row keeps its old key unchanged.
#[tokio::test]
async fn ai_api_key_refused_when_no_encryption_key() {
    if skip_without_database().await {
        return;
    }
    let mut state = ai_state().await;
    // What the server would run with if OXPLOY_DATA_KEY were unset or
    // failed to parse (state.rs resolve: both yield no key).
    state.encryption_key = None;
    let org = new_organization(&state, "No Key Org").await;

    // Creating a provider with an API key is refused — never stored plaintext.
    let (status, body) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Plaintext provider",
            "api_url": "https://api.example.com/v1",
            "api_key": "sk-plain",
            "model": "gpt-4",
            "organization_id": org
        }),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(
        body.to_string().contains("OXPLOY_DATA_KEY"),
        "the error must tell the operator which variable to set: {body}"
    );

    // Nothing was stored.
    let rows = oxploy_infra::db::entities::ai::Entity::find().all(&state.db).await.unwrap();
    assert!(rows.is_empty(), "a provider was stored without encryption: {rows:?}");

    // A pre-existing row (say, a legacy plaintext one) cannot gain a new
    // key either: the update is refused and the stored value is untouched.
    let legacy = oxploy_infra::db::entities::ai::ActiveModel {
        ai_id: Set("ai_legacy_01".to_string()),
        name: Set("Legacy".to_string()),
        api_url: Set("https://legacy.example.com/v1".to_string()),
        api_key: Set("sk-legacy".to_string()),
        model: Set("gpt-4".to_string()),
        is_enabled: Set(false),
        organization_id: Set(org),
        created_at: Set("2025-01-01T00:00:00Z".to_string()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, body) =
        call_json(&state, "PATCH", "/ai/ai_legacy_01", json!({"api_key": "sk-new-plaintext"}))
            .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(
        body.to_string().contains("OXPLOY_DATA_KEY"),
        "the error must tell the operator which variable to set: {body}"
    );
    let row = raw_ai_row(&state.db, &legacy.ai_id).await;
    assert_eq!(row.api_key, "sk-legacy", "a new key was stored without encryption");
}

/// A non-empty custom provider list is an allow-list: URLs outside it are
/// rejected with a validation error and never stored (upstream
/// saveAiSettings throws FORBIDDEN for the same condition).
#[tokio::test]
async fn ai_custom_provider_allow_list_rejects_unknown_urls() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let fake = FakeOpenAi::start().await;
    let org = new_organization(&state, "Locked Org").await;

    let (status, _) = call_json(
        &state,
        "PUT",
        "/ai/custom-providers",
        json!({
            "organization_id": org,
            "providers": [{"name": "FakeAI", "api_url": fake.base_url()}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Evil",
            "api_url": "https://evil.example/v1",
            "api_key": "sk-evil",
            "model": "evil-model",
            "organization_id": org,
            "is_enabled": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("api_url"), "the error must point at api_url: {body}");

    // Nothing was stored, so nothing can be enabled or contacted.
    let (status, enabled) = call(&state, "GET", "/ai/enabled").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(enabled, json!([]));
    assert_eq!(fake.recorded().await.len(), 0);

    // The matching URL (this time with a trailing slash) is still accepted.
    let (status, created) = call_json(
        &state,
        "POST",
        "/ai",
        json!({
            "name": "Good",
            "api_url": format!("{}/", fake.base_url()),
            "api_key": "sk-good",
            "model": "fake-model",
            "organization_id": org,
            "is_enabled": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
}

// ---------------------------------------------------------------------------
// save_ai_custom_providers: lost updates and corrupt metadata (final audit)
// ---------------------------------------------------------------------------

/// A save must not clobber metadata keys written by a concurrent writer.
///
/// `save_ai_custom_providers` replaces one key of the `organization.metadata`
/// JSON blob, but it read the row, merged in memory, and wrote the whole
/// column back with a plain primary-key UPDATE. Any writer that committed a
/// different metadata key between that read and that write was lost
/// wholesale. Reproduced deterministically: the racing writer updates the row
/// inside a transaction it commits only once the save is already in flight —
/// the save must take the row lock, wait, and re-read what that writer left
/// instead of overwriting the column.
#[tokio::test]
async fn ai_custom_providers_save_preserves_concurrent_metadata_writers() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let org_id = new_organization(&state, "Metadata Race Org").await;

    // The racing writer: another feature storing its own metadata key, mid
    // transaction. The uncommitted update is invisible to plain reads and
    // holds the row lock until commit — exactly the window a lost update
    // hides in.
    let writer = state.db.begin().await.unwrap();
    writer
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                r#"UPDATE "organization" SET metadata = '{{"migrator_state":"mid-migration"}}' WHERE id = '{org_id}'"#,
            ),
        ))
        .await
        .unwrap();

    let db = state.db.clone();
    let save_org = org_id.clone();
    let save = tokio::spawn(async move {
        oxploy_infra::db::services::infra::save_ai_custom_providers(
            &db,
            &save_org,
            &[oxploy_infra::db::services::infra::AiCustomProvider {
                name: "RaceAI".to_owned(),
                api_url: "http://10.9.0.1:9000/v1".to_owned(),
            }],
        )
        .await
    });

    // The save is in flight and must not conclude while the racing writer
    // still holds the row: it has to queue behind the same row lock.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!save.is_finished(), "save concluded while another metadata writer still held the row");

    writer.commit().await.unwrap();
    let saved = save.await.unwrap().expect("save must succeed");
    assert_eq!(saved.len(), 1);

    // The racing writer's key survived, and so did the provider list.
    let row = oxploy_infra::db::entities::organization::Entity::find_by_id(org_id)
        .one(&state.db)
        .await
        .unwrap()
        .expect("organization exists");
    let metadata: Value =
        serde_json::from_str(row.metadata.as_deref().expect("metadata set")).unwrap();
    assert_eq!(
        metadata["migrator_state"], "mid-migration",
        "a concurrent metadata writer was clobbered: {metadata}"
    );
    assert_eq!(metadata["ai_providers"][0]["api_url"], "http://10.9.0.1:9000/v1");
}

/// A save must refuse — not silently wipe — unparseable stored metadata.
///
/// The old save parsed `organization.metadata` with
/// `unwrap_or_else(|_| Map::new())`, so a row whose metadata was corrupt (a
/// crashed write, a bad manual edit) was quietly reset to
/// `{"ai_providers": ...}`, destroying the stored bytes without a trace. The
/// read path stays tolerant (an empty list, like upstream); only the
/// overwrite must be refused.
#[tokio::test]
async fn ai_custom_providers_save_refuses_corrupt_metadata() {
    if skip_without_database().await {
        return;
    }
    let state = ai_state().await;
    let org_id = new_organization(&state, "Corrupt Metadata Org").await;

    // Corrupt the blob directly, as a crash or a bad manual edit would.
    let stored = oxploy_infra::db::entities::organization::Entity::find_by_id(&org_id)
        .one(&state.db)
        .await
        .unwrap()
        .expect("organization exists");
    let mut corrupt: oxploy_infra::db::entities::organization::ActiveModel = stored.into();
    corrupt.metadata = Set(Some("{not json".to_owned()));
    corrupt.update(&state.db).await.unwrap();

    let err = oxploy_infra::db::services::infra::save_ai_custom_providers(
        &state.db,
        &org_id,
        &[oxploy_infra::db::services::infra::AiCustomProvider {
            name: "RefusedAI".to_owned(),
            api_url: "http://10.9.0.2:9000/v1".to_owned(),
        }],
    )
    .await
    .expect_err("saving over corrupt metadata must fail, not reset it");
    assert!(matches!(err, sea_orm::DbErr::Json(_)), "unexpected error: {err:?}");

    // The corrupt bytes are exactly what they were — nothing was overwritten.
    let row = oxploy_infra::db::entities::organization::Entity::find_by_id(org_id)
        .one(&state.db)
        .await
        .unwrap()
        .expect("organization exists");
    assert_eq!(row.metadata.as_deref(), Some("{not json"));
}
