#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Whitelabel settings endpoint tests (IAM-028, P14.S09).
//!
//! These run in the default build: the cloud gate is gone (IAM-025 /
//! P14.S02), so the whitelabel router ships to everyone. Run with:
//! `cargo test -p oxploy-api whitelabel_`
//!
//! Proves the two acceptance lines: settings survive a restart (persisted in
//! `web_server_settings.whitelabeling_config`, no in-memory store), and an
//! SVG carrying active content is rejected. Also proves the public read for
//! the login page needs no session, uploads are validated by type (magic
//! bytes, not filenames) and size, and stored files are served back.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ConnectionTrait, DatabaseBackend, Set, Statement};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "test-session-token-for-whitelabel-tests";
const MEMBER_TOKEN: &str = "test-session-token-for-whitelabel-member";

/// One 1×1 transparent PNG (magic bytes are what the type check reads).
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG magic
    0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR chunk
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, // bit depth, CRC
];

/// A minimal, well-formed SVG logo with no active content.
const CLEAN_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#f00"/></svg>"##;

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, role: &str) {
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
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_session(db: &sea_orm::DatabaseConnection, id: &str, user_id: &str, token: &str) {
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

/// Seed an admin (role "admin") and a plain member (any other role).
async fn setup_users(db: &sea_orm::DatabaseConnection) {
    insert_user(db, "wl-admin-user", "admin@whitelabel.test", "admin").await;
    insert_session(db, "wl-admin-session", "wl-admin-user", ADMIN_TOKEN).await;
    insert_user(db, "wl-member-user", "member@whitelabel.test", "member").await;
    insert_session(db, "wl-member-session", "wl-member-user", MEMBER_TOKEN).await;
}

/// A test state whose `data_dir` is a writable temp directory (uploads land
/// there), so tests never touch `/var/lib/oxploy`.
fn state_with_dir(db: sea_orm::DatabaseConnection, dir: &std::path::Path) -> AppState {
    let mut state = AppState::new_test(db);
    state.config =
        Arc::new(AppConfig { data_dir: dir.display().to_string(), ..AppConfig::default() });
    state
}

/// A fresh state, seeded users, temp data dir. Keep the `TempDir` alive.
async fn whitelabel_state() -> (AppState, tempfile::TempDir) {
    let db = create_test_db_core().await;
    setup_users(&db).await;
    let dir = tempfile::tempdir().expect("tempdir");
    (state_with_dir(db, dir.path()), dir)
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

/// POST a multipart file upload (field name `file`).
async fn upload_as(
    state: &AppState,
    uri: &str,
    filename: &str,
    bytes: Vec<u8>,
    token: &str,
) -> (StatusCode, Value) {
    let boundary = "oxploy-whitelabel-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\ncontent-type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"))
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(Body::from(body))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({ "_raw": text, "_note": "body was not JSON" }));
    (status, value)
}

/// POST a multipart file upload (field name `file`) as the admin.
async fn upload(
    state: &AppState,
    uri: &str,
    filename: &str,
    bytes: Vec<u8>,
) -> (StatusCode, Value) {
    upload_as(state, uri, filename, bytes, ADMIN_TOKEN).await
}

/// Fetch a raw (non-JSON) public resource, optionally without a session.
async fn fetch_raw(
    state: &AppState,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Option<String>, Vec<u8>) {
    let mut builder = Request::builder().method("GET").uri(uri);
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-oxploy_session={token}"));
    }
    let req = builder.body(Body::empty()).unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let content_type =
        resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(String::from);
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap().to_vec();
    (status, content_type, bytes)
}

// ---------------------------------------------------------------------------
// Acceptance: settings survive a restart
// ---------------------------------------------------------------------------

/// The old in-memory store lost everything on restart. Settings (and an
/// uploaded logo) must now live in the database + data dir: a brand-new
/// `AppState` over the same database reads them back.
#[tokio::test]
async fn whitelabel_settings_survive_restart() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    setup_users(&db).await;
    let dir = tempfile::tempdir().expect("tempdir");

    let first = state_with_dir(db.clone(), dir.path());
    let (status, body) = call_json(
        &first,
        "PUT",
        "/whitelabel",
        json!({"app_name": "Acme", "primary_color": "#ff0000", "secondary_color": "#00ff00"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = upload(&first, "/whitelabel/logo", "logo.svg", CLEAN_SVG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    drop(first);

    let restarted = state_with_dir(db, dir.path());
    let (status, body) = call(&restarted, "GET", "/whitelabel").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_name"], json!("Acme"));
    assert_eq!(body["primary_color"], json!("#ff0000"));
    assert_eq!(body["secondary_color"], json!("#00ff00"));
    assert_eq!(body["accent_color"], json!("#06b6d4"), "unset fields keep defaults");
    assert_eq!(body["configured"], json!(true));
    assert_eq!(body["logo_url"], json!("/api/v1/whitelabel/logo"));

    let (status, content_type, bytes) = fetch_raw(&restarted, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("image/svg+xml"));
    assert_eq!(bytes, CLEAN_SVG);
}

// ---------------------------------------------------------------------------
// Acceptance: an SVG with a script is rejected or sanitized
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whitelabel_svg_with_script_tag_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let evil = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", evil.to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["detail"].as_str().unwrap_or_default().contains("script"),
        "the rejection must say why: {body}"
    );
    // The logo must NOT be stored after a rejection.
    let (_, body) = call(&state, "GET", "/whitelabel").await;
    assert_eq!(body["logo_url"], Value::Null, "{body}");
    let (status, _, _) = fetch_raw(&state, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn whitelabel_svg_with_event_handler_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let evil = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"></svg>"#;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", evil.to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn whitelabel_svg_with_javascript_url_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let evil = br#"<svg xmlns="http://www.w3.org/2000/svg"><a xlink:href="javascript:alert(1)"><text>x</text></a></svg>"#;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", evil.to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn whitelabel_svg_with_data_uri_is_rejected() {
    if skip_without_database().await {
        return;
    }
    // A data: URI can smuggle a nested SVG with its own script.
    let (state, _dir) = whitelabel_state().await;
    let evil = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="data:image/svg+xml;base64,PHN2Zz48c2NyaXB0Lz48L3N2Zz4="/></svg>"#;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", evil.to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn whitelabel_svg_with_char_ref_encoded_uris_is_rejected() {
    if skip_without_database().await {
        return;
    }
    // The browser's XML parser decodes character references in attribute
    // values before the URI is used, so "&#106;avascript:" IS "javascript:"
    // at render time — while the raw bytes carry no literal scheme for a
    // substring scan to find. Every spelling of the encoding must be
    // rejected: decimal and hex references, and a reference that decodes to
    // a tab (URL parsers strip \t, closing the gap to "javascript:").
    let (state, _dir) = whitelabel_state().await;
    let cases: &[&[u8]] = &[
        br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><a xlink:href="&#106;avascript:alert(1)"><text>x</text></a></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><a xlink:href="&#x6A;avascript:alert(1)"><text>x</text></a></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="&#100;ata:image/svg+xml;base64,PHN2Zz48c2NyaXB0Lz48L3N2Zz4="/></svg>"#,
        br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><a xlink:href="java&#9;script:alert(1)"><text>x</text></a></svg>"#,
    ];
    for evil in cases {
        let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", evil.to_vec()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "encoded URI must be rejected: {body}");
    }
    // Nothing may be stored after the rejections.
    let (_, body) = call(&state, "GET", "/whitelabel").await;
    assert_eq!(body["logo_url"], Value::Null, "{body}");
}

#[tokio::test]
async fn whitelabel_clean_svg_logo_is_accepted_and_served() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", CLEAN_SVG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["logo_url"], json!("/api/v1/whitelabel/logo"));

    // The login page fetches the logo without a session.
    let (status, content_type, bytes) = fetch_raw(&state, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("image/svg+xml"));
    assert_eq!(bytes, CLEAN_SVG);
}

// ---------------------------------------------------------------------------
// Type and size validation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whitelabel_png_logo_is_accepted_and_served() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.png", TINY_PNG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, content_type, bytes) = fetch_raw(&state, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("image/png"));
    assert_eq!(bytes, TINY_PNG);
}

#[tokio::test]
async fn whitelabel_favicon_is_accepted_and_served() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    // ICO magic: reserved=0, type=1 (icon).
    let ico = vec![0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x10, 0x10, 0x00, 0x00];
    let (status, body) = upload(&state, "/whitelabel/favicon", "favicon.ico", ico.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["favicon_url"], json!("/api/v1/whitelabel/favicon"));
    let (status, content_type, bytes) = fetch_raw(&state, "/whitelabel/favicon", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("image/x-icon"));
    assert_eq!(bytes, ico);
}

#[tokio::test]
async fn whitelabel_logo_with_wrong_magic_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    // A text file named .png: the type check reads bytes, not names.
    let (status, body) =
        upload(&state, "/whitelabel/logo", "evil.png", b"definitely not a png".to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn whitelabel_oversized_logo_is_rejected() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let mut huge = TINY_PNG.to_vec();
    huge.resize(3 * 1024 * 1024, 0);
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.png", huge).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["detail"].as_str().unwrap_or_default().contains("larger"),
        "the rejection must say it is the size: {body}"
    );
}

// ---------------------------------------------------------------------------
// Public read for the login page + auth
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whitelabel_public_read_needs_no_session() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) = send(&state, "GET", "/whitelabel/public", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_name"], json!("Oxploy"));
    assert_eq!(body["primary_color"], json!("#6366f1"));
    assert_eq!(body["configured"], json!(false));
    assert_eq!(body["logo_url"], Value::Null);

    let (status, body) = call_json(&state, "PUT", "/whitelabel", json!({"app_name": "Acme"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&state, "GET", "/whitelabel/public", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_name"], json!("Acme"));
}

#[tokio::test]
async fn whitelabel_settings_read_requires_a_session() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, _) = send(&state, "GET", "/whitelabel", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn whitelabel_update_requires_admin() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) =
        send(&state, "PUT", "/whitelabel", Some(json!({"app_name": "Hax"})), Some(MEMBER_TOKEN))
            .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // A well-formed upload from a non-admin is refused too (the multipart
    // body must be valid so the request reaches the admin check), and the
    // logo must not be stored.
    let (status, body) =
        upload_as(&state, "/whitelabel/logo", "logo.png", TINY_PNG.to_vec(), MEMBER_TOKEN).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, body) = call(&state, "GET", "/whitelabel").await;
    assert_eq!(body["logo_url"], Value::Null, "{body}");
}

// ---------------------------------------------------------------------------
// Field validation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whitelabel_color_must_be_hex() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) =
        call_json(&state, "PUT", "/whitelabel", json!({"primary_color": "#zzzzzz"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Empty app name is refused too.
    let (status, body) = call_json(&state, "PUT", "/whitelabel", json!({"app_name": ""})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[tokio::test]
async fn whitelabel_unknown_fields_are_refused() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) =
        call_json(&state, "PUT", "/whitelabel", json!({"app_name": "Acme", "nope": 1})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

// ---------------------------------------------------------------------------
// Failure cleanup: no orphaned branding files
// ---------------------------------------------------------------------------

/// `store_image` writes the file to disk BEFORE persisting the settings row.
/// When that save fails, the just-written file used to be orphaned: no DB row
/// referenced it and no cleanup path existed, so repeated failed saves
/// accumulated files. The file must be removed again on the error path.
#[tokio::test]
async fn whitelabel_failed_save_leaves_no_orphaned_branding_file() {
    if skip_without_database().await {
        return;
    }
    let (state, dir) = whitelabel_state().await;

    // Configure once so the `default` settings row exists; later saves take
    // the UPDATE path inside `save_stored`, which the trigger below breaks.
    let (status, body) = call_json(&state, "PUT", "/whitelabel", json!({"app_name": "Acme"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Inject the failure after the file write: a BEFORE UPDATE trigger on
    // web_server_settings raises, so `load_stored` (SELECT) still succeeds
    // while `save_stored` (UPDATE) fails — exactly the reported path.
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE FUNCTION wl_boom_update() RETURNS trigger LANGUAGE plpgsql AS $fn$ \
             BEGIN RAISE EXCEPTION 'injected save failure'; END $fn$",
        ))
        .await
        .expect("create trigger function");
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER wl_boom_update BEFORE UPDATE ON web_server_settings \
             FOR EACH ROW EXECUTE FUNCTION wl_boom_update()",
        ))
        .await
        .expect("create trigger");

    let (status, body) = upload(&state, "/whitelabel/logo", "logo.svg", CLEAN_SVG.to_vec()).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");

    // The just-written file must not linger in the branding dir: nothing
    // references it, so leaving it is an unbounded leak.
    let branding = dir.path().join("whitelabel");
    let leftover: Vec<std::path::PathBuf> = std::fs::read_dir(&branding)
        .map_or_else(|_| Vec::new(), |rd| rd.filter_map(Result::ok).map(|e| e.path()).collect());
    assert!(leftover.is_empty(), "a failed save must not orphan branding files: {leftover:?}");

    // The settings that were already persisted survive untouched (the
    // trigger only fires on UPDATE, so reads still work).
    let (status, body) = call(&state, "GET", "/whitelabel").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_name"], json!("Acme"));
    assert_eq!(body["logo_url"], Value::Null, "the failed upload stored nothing: {body}");
}

// ---------------------------------------------------------------------------
// Removal and reset (P17.S26, UI-044)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn whitelabel_logo_and_favicon_can_be_removed() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.png", TINY_PNG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ico = vec![0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x10, 0x10, 0x00, 0x00];
    let (status, body) = upload(&state, "/whitelabel/favicon", "favicon.ico", ico).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = call(&state, "DELETE", "/whitelabel/logo").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["logo_url"], Value::Null, "the logo is gone: {body}");
    assert_eq!(
        body["favicon_url"],
        json!("/api/v1/whitelabel/favicon"),
        "the favicon stays: {body}"
    );
    let (status, _ct, _bytes) = fetch_raw(&state, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = call(&state, "DELETE", "/whitelabel/favicon").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["favicon_url"], Value::Null, "the favicon is gone: {body}");
}

#[tokio::test]
async fn whitelabel_reset_restores_the_defaults() {
    if skip_without_database().await {
        return;
    }
    let (state, _dir) = whitelabel_state().await;
    let (status, body) = call_json(
        &state,
        "PUT",
        "/whitelabel",
        json!({"app_name": "Acme", "primary_color": "#112233"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["configured"], json!(true));
    let (status, body) = upload(&state, "/whitelabel/logo", "logo.png", TINY_PNG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = call(&state, "DELETE", "/whitelabel").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_name"], json!("Oxploy"));
    assert_eq!(body["primary_color"], json!("#6366f1"));
    assert_eq!(body["logo_url"], Value::Null);
    assert_eq!(body["configured"], json!(false), "a reset panel shows its own look: {body}");
    let (status, _ct, _bytes) = fetch_raw(&state, "/whitelabel/logo", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
