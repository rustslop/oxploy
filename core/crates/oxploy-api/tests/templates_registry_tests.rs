#![allow(clippy::unwrap_used, clippy::panic)]
//! Template registry reachability and honest unavailability (TPL-012).
//!
//! The rebrand pointed `DEFAULT_REGISTRY_URL` at a host that is not
//! deployed, so in every install the registry fetch fails — and the compose
//! endpoints answered that failure with fake success: `GET
//! /compose/templates` returned `200 {"templates": []}` from the (usually
//! absent) local catalog and `GET /compose/templates/tags` returned
//! `{"tags": []}`. These tests pin the two halves of the fix: the registry
//! URL comes from configuration (so a reachable, layout-compatible registry
//! can be used today), and an unreachable registry with nothing to fall
//! back to is an upstream error, never an empty success.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const AUTH_TOKEN: &str = "test-session-token-for-templates-registry-tests";

/// Nothing listens on port 1 of loopback — connection refused, fast.
const UNROUTABLE_REGISTRY: &str = "http://127.0.0.1:1";

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;

    let now = Utc::now().naive_utc();
    let user_id = "test-admin-user-id";
    let user = oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@test.com".to_string()),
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
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    };
    user.insert(db).await.unwrap();
    let session = oxploy_infra::db::entities::session::ActiveModel {
        id: Set("test-session-id".to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(hash_session_token(AUTH_TOKEN)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    };
    session.insert(db).await.unwrap();
}

/// State whose registry points at `registry_url` and whose data dir is a
/// fresh temp dir (no local catalog unless the test writes one).
async fn state_with_registry(registry_url: &str) -> (AppState, tempfile::TempDir) {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        data_dir: dir.path().display().to_string(),
        templates_registry_url: registry_url.to_owned(),
        ..AppConfig::default()
    };
    let mut state = AppState::new_test(db);
    state.config = Arc::new(config);
    (state, dir)
}

/// Send a request through the API router, with auth.
async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let app = routers::build_api_v1(state).with_state(state.clone());
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"));
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({ "_raw": text, "_note": "body was not JSON" }));
    (status, value)
}

/// A one-template registry speaking the `meta.json` + `blueprints/{id}/…`
/// layout, so tests prove the configured URL is actually used.
struct FakeRegistry {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl FakeRegistry {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let recorded = Arc::clone(&recorded);
                tokio::spawn(async move {
                    if let Err(e) = serve_registry(stream, recorded).await {
                        panic!("fake registry server error: {e}");
                    }
                });
            }
        });
        Self { port, requests, handle: Some(handle) }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn stop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }

    fn paths(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

/// Answer one GET like the template registry would.
async fn serve_registry(
    mut stream: TcpStream,
    recorded: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    // GETs only: headers end the request.
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let path = head
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    recorded.lock().unwrap().push(path.clone());

    let (ctype, body): (&str, String) = match path.as_str() {
        "/meta.json" => (
            "application/json",
            json!([{
                "id": "wordpress",
                "name": "WordPress",
                "description": "Fake registry WordPress",
                "version": "1.0.0",
                "logo": "",
                "links": {"github": "https://github.com/wordpress/wordpress"},
                "tags": ["cms", "php"]
            }])
            .to_string(),
        ),
        "/blueprints/wordpress/template.toml" => (
            "text/plain",
            "[metadata]\nid = \"wordpress\"\n\n[variables]\nmain_domain = \"${domain}\"\n\n[config]\nisolated = true\n\n[[config.domains]]\nserviceName = \"wordpress\"\nport = 80\n".to_owned(),
        ),
        "/blueprints/wordpress/docker-compose.yml" => (
            "text/plain",
            "services:\n  wordpress:\n    image: wordpress:fake-registry\n".to_owned(),
        ),
        _ => ("application/json", json!({"error": "not found"}).to_string()),
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

/// An unreachable registry with no local catalog serves the bundled
/// catalog (TPL-011) and says so: never `200 {"templates": []}`, which
/// would pretend the marketplace is just empty while every fetch fails
/// (TPL-012). The remote block names the registry it could not reach.
#[tokio::test]
async fn unreachable_registry_without_local_catalog_serves_the_bundled_catalog() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = state_with_registry(UNROUTABLE_REGISTRY).await;
    let (status, body) = send(&state, "GET", "/compose/templates", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let templates = body["templates"].as_array().expect("templates array");
    assert_eq!(templates.len(), 353, "the bundled catalog lists with no network");
    assert!(templates.iter().any(|t| t["id"] == json!("uptime-kuma")));
    assert_eq!(body["remote"]["status"], json!("unavailable"), "{body}");
    let error = body["remote"]["error"].as_str().unwrap_or_default();
    assert!(error.contains(UNROUTABLE_REGISTRY), "remote.error must name the registry: {body}");
    // Search narrows the bundled list (TPL-010).
    let (status, body) = send(&state, "GET", "/compose/templates?search=uptime%20kuma", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = body["templates"].as_array().expect("templates array");
    assert!(found.iter().any(|t| t["id"] == json!("uptime-kuma")), "{body}");
    assert!(found.len() < 353, "search must narrow the list: {body}");
}

/// Same for tags: `{"tags": []}` from a dead registry is indistinguishable
/// from a template that genuinely has no tags.
#[tokio::test]
async fn unreachable_registry_tags_is_an_upstream_error_not_empty() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = state_with_registry(UNROUTABLE_REGISTRY).await;
    let (status, body) =
        send(&state, "GET", "/compose/templates/tags?template_id=wordpress", None).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(
        body["detail"].as_str().unwrap_or_default().contains("template registry"),
        "the error must name the registry: {body}"
    );
}

/// The designed fallback is untouched: a local catalog in
/// `{data_dir}/templates` still serves the list when the registry is down.
#[tokio::test]
async fn unreachable_registry_still_serves_a_present_local_catalog() {
    if skip_without_database().await {
        return;
    }
    let (state, dir) = state_with_registry(UNROUTABLE_REGISTRY).await;
    let catalog = dir.path().join("templates");
    std::fs::create_dir_all(&catalog).unwrap();
    std::fs::write(
        catalog.join("starter.json"),
        serde_json::to_string(&json!({
            "id": "starter",
            "name": "Starter",
            "description": "Local catalog entry",
            "version": "1.0.0",
            "logo": "",
            "links": {"github": "https://example.com/repo"},
            "tags": ["local"]
        }))
        .unwrap(),
    )
    .unwrap();

    let (status, body) = send(&state, "GET", "/compose/templates", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let templates = body["templates"].as_array().expect("templates array");
    assert!(templates.iter().any(|t| t["id"] == json!("starter")), "{body}");
    assert_eq!(templates.len(), 354, "the local entry joins the 353 bundled ones: {body}");
    assert_eq!(body["remote"]["status"], json!("unavailable"), "{body}");
}

/// List, tags and preview must all read the configured registry URL —
/// otherwise `OXPLOY_TEMPLATES_REGISTRY` would fix the list but leave
/// deploys hitting the dead default.
#[tokio::test]
async fn list_tags_and_preview_use_the_configured_registry() {
    if skip_without_database().await {
        return;
    }
    let fake = FakeRegistry::start().await;
    let (state, _dir) = state_with_registry(&fake.base_url()).await;

    let (status, body) = send(&state, "GET", "/compose/templates", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let templates = body["templates"].as_array().expect("templates array");
    assert!(templates.iter().any(|t| t["id"] == json!("wordpress")), "{body}");
    assert_eq!(templates.len(), 354, "the registry entry joins the 353 bundled ones: {body}");

    let (status, body) =
        send(&state, "GET", "/compose/templates/tags?template_id=wordpress", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tags"], json!(["cms", "php"]), "{body}");

    let (status, body) = send(
        &state,
        "POST",
        "/compose/templates/preview",
        Some(json!({"template_id": "wordpress", "variables": {}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let resolved = body["resolvedCompose"].as_str().unwrap_or_default();
    assert!(
        resolved.contains("wordpress:fake-registry"),
        "compose must come from the configured registry: {body}"
    );

    let paths = fake.paths();
    assert!(
        paths.contains(&"/meta.json".to_owned())
            && paths.contains(&"/blueprints/wordpress/docker-compose.yml".to_owned()),
        "the configured registry must have been fetched: {paths:?}"
    );
}

/// Refresh replaces the cached remote list (TPL-009): after a refresh the
/// cache on disk holds the registry's list, a listing serves it while the
/// registry is down, and a refresh against a dead registry with no cache
/// is an upstream error that writes nothing.
#[tokio::test]
async fn refresh_caches_the_remote_list_and_a_dead_refresh_writes_nothing() {
    if skip_without_database().await {
        return;
    }
    let mut fake = FakeRegistry::start().await;
    let (state, dir) = state_with_registry(&fake.base_url()).await;
    let (status, body) = send(&state, "POST", "/compose/templates/refresh", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cache_path = dir.path().join("templates/.registry/meta.json");
    let cached = std::fs::read_to_string(&cache_path).expect("refresh writes the cache");
    assert!(cached.contains("wordpress"), "{cached}");

    fake.stop();
    let (status, body) = send(&state, "GET", "/compose/templates", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["remote"]["status"], json!("cached"), "{body}");
    let templates = body["templates"].as_array().expect("templates array");
    assert!(templates.iter().any(|t| t["id"] == json!("wordpress")), "{body}");

    let (dead_state, dead_dir) = state_with_registry(UNROUTABLE_REGISTRY).await;
    let (status, body) =
        send(&dead_state, "POST", "/compose/templates/refresh", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(
        !dead_dir.path().join("templates/.registry/meta.json").exists(),
        "a failed refresh must leave no cache behind"
    );
}
