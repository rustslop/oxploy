#![allow(clippy::unwrap_used)]
//! P14.S02 / IAM-025 — the cloud gate is gone (decision D-02).
//!
//! Self-hosted builds get the whole product: SCIM, forward-auth, the
//! license status endpoints, whitelabel and the audit middleware must
//! compile and answer in the DEFAULT build, with no Cargo feature turned
//! on. The only surviving gate is Stripe billing (`billing` feature,
//! decision O-2), which P19.S01 either builds or deletes.
//!
//! Route-presence is asserted the honest way: a gated-away route answers
//! `404`, an existing one answers its real status (401 without a session,
//! 200 for the public branding read).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::state::AppState;
use oxploy_api::{app, routers};
use oxploy_infra::db::entities::audit_log;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::Value;

const ADMIN_TOKEN: &str = "test-session-token-for-no-cloud-gate-tests";

async fn insert_admin(db: &sea_orm::DatabaseConnection) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("ncg-admin-user".to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@no-cloud-gate.test".to_string()),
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
    .insert(db)
    .await
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("ncg-admin-session".to_string()),
        user_id: Set("ncg-admin-user".to_string()),
        token: Set(oxploy_auth::hash_session_token(ADMIN_TOKEN)),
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

async fn state() -> AppState {
    let db = create_test_db_core().await;
    insert_admin(&db).await;
    AppState::new_test(db)
}

fn api(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        // The rate-limited builders key their governor on the client IP.
        .header("x-forwarded-for", "127.0.0.1");
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-oxploy_session={token}"));
    }
    let req = builder.body(Body::empty()).unwrap();
    let resp = tower::ServiceExt::oneshot(router.clone(), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|_| serde_json::json!({ "_raw": text, "_note": "body was not JSON" }));
    (status, value)
}

/// The routes the `cloud` feature used to hide must answer in the default
/// build. `401`/`400` prove the route exists and does its real work; a
/// missing module would answer `404`.
#[tokio::test]
async fn default_build_exposes_the_formerly_gated_routes() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let router = api(&state);

    for (method, uri, expected) in [
        ("GET", "/scim/v2/Users", StatusCode::UNAUTHORIZED),
        ("GET", "/sso/forward-auth", StatusCode::UNAUTHORIZED),
        ("GET", "/license", StatusCode::UNAUTHORIZED),
        // The auth extractor runs before the multipart extractor, so an
        // anonymous upload is a 401 (a missing route would be a 404).
        ("POST", "/whitelabel/logo", StatusCode::UNAUTHORIZED),
        ("GET", "/settings/gpu/status", StatusCode::UNAUTHORIZED),
    ] {
        let (status, body) = call(&router, method, uri, None).await;
        assert_eq!(status, expected, "{method} {uri}: {body}");
    }

    // The login page's public branding read needs no session at all.
    let (status, body) = call(&router, "GET", "/whitelabel/public", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// GPU status must run the real `nvidia-smi` probe for everyone, not the
/// old non-cloud stub that answered a hardcoded `gpu_available: false`
/// with `driver`/`runtime` nulls and no error detail. Without a GPU the
/// honest answer carries an `error` field.
#[tokio::test]
async fn gpu_status_runs_the_real_probe_in_the_default_build() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let router = api(&state);

    let (status, body) = call(&router, "GET", "/settings/gpu/status", Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let available = body["gpu_available"].as_bool();
    assert!(available.is_some(), "gpu_available must be a boolean: {body}");
    if available == Some(false) {
        assert!(
            body.get("error").is_some_and(|e| !e.is_null()),
            "an unavailable GPU must be reported with the probe's error, not a stub: {body}"
        );
    }
}

/// The audit middleware used to be compiled only behind the cloud feature;
/// in the default build every mutating (non-5xx) API call must leave an
/// audit row. The write is fire-and-forget, so poll until it lands.
#[tokio::test]
async fn audit_layer_records_mutations_in_the_default_build() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let router = app(state.clone());

    let (status, body) = call(&router, "POST", "/api/v1/organizations", Some(ADMIN_TOKEN)).await;
    assert!(status.is_success() || status.is_client_error(), "unexpected {status}: {body}");

    let mut seen = false;
    for _ in 0..100 {
        let rows = audit_log::Entity::find()
            .filter(audit_log::Column::ResourceType.eq("Organization"))
            .all(&state.db)
            .await
            .unwrap();
        if rows.iter().any(|r| r.action == "create") {
            seen = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(seen, "the POST /api/v1/organizations must have written an audit row");
}

/// Stripe billing is the one feature still gated (decision O-2, P19.S01):
/// in the default build its routes must not exist. (With `--features
/// billing` they do exist and answer `501` — proven by the
/// `billing_endpoints` module in `no_fake_success_tests.rs`.)
#[cfg(not(feature = "billing"))]
#[tokio::test]
async fn billing_stays_behind_the_only_remaining_gate() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let router = api(&state);

    for (method, uri) in [("GET", "/billing/plans"), ("POST", "/billing/webhook")] {
        let (status, body) = call(&router, method, uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {body}");
    }
}

/// The Acceptance grep, pinned: no `cloud` Cargo feature gate may appear
/// anywhere under `core/crates` — in code, comments or manifests — outside
/// billing (Stripe, the one gate held for P19.S01).
///
/// One documented exception survives, enforced here by exact position:
/// a prose `//!` doc comment inside `m20250907_000004_add_cloud_gated_tables.rs`,
/// a dated migration whose bytes are sha256-frozen by the append-only ledger
/// (`tests/migrations-append-only.txt`, decision D-16) — editing it is
/// forbidden even for comments, so the historical mention stays. It is
/// history, not a gate: any real `cfg` attribute, or a second match
/// anywhere, fails this test.
#[test]
fn no_cloud_feature_gate_remains_outside_the_frozen_migration_comment() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../core/crates");
    let mut files = Vec::new();
    collect_all_files(&root, &mut files);
    assert!(!files.is_empty(), "scanned no files under {}", root.display());

    // Mirrors the Verify command: every match, minus lines mentioning
    // billing (the surviving Stripe gate's own lines).
    let mut offenders = Vec::new();
    for path in &files {
        let text = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
        for (idx, line) in text.lines().enumerate() {
            if line.contains("feature = \"cloud\"") && !line.contains("billing") {
                offenders.push((
                    path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    idx + 1,
                    line.trim().to_owned(),
                ));
            }
        }
    }

    assert_eq!(
        offenders,
        vec![(
            "m20250907_000004_add_cloud_gated_tables.rs".to_owned(),
            10,
            "//! behind `cfg(feature = \"cloud\")` per master-plan convention.".to_owned(),
        )],
        "the only allowed survivor is the frozen migration's historical comment (D-16 ledger); \
         anything else is a real cloud gate (IAM-025)"
    );
}

fn collect_all_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_all_files(&path, out);
        } else {
            out.push(path);
        }
    }
}
