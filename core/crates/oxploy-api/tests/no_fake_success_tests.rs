#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P00.S06 — no endpoint returns fake success (REP-006, decision D-13).
//!
//! Unimplemented work answers `501` problem+json with a clear message, a
//! remote server is never reported valid from a local Docker ping, an
//! accepted filter is actually applied, and a source scan keeps stub
//! markers out of the routers unless they are explicitly allow-listed.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use oxploy_api::error::ApiError;
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-no-fake-success-tests";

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

async fn state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

/// Send a body-less request through the API router, with auth.
async fn call(state: &AppState, method: &str, uri: &str) -> (StatusCode, Value) {
    send(state, method, uri, None).await
}

/// Send a JSON request through the API router, with auth.
async fn call_json(state: &AppState, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send(state, method, uri, Some(body)).await
}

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

async fn new_organization(state: &AppState) -> String {
    let (status, org) = call_json(
        state,
        "POST",
        "/organizations",
        json!({"name": "org", "owner_id": "test-admin-user-id"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    org["id"].as_str().unwrap().to_owned()
}

/// `ApiError::NotImplemented` answers 501 problem+json with a clear detail.
#[tokio::test]
async fn no_fake_success_not_implemented_is_501_problem_json() {
    let resp =
        ApiError::NotImplemented("restore-with-logs is not implemented".into()).into_response();
    assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED);
    let ct = resp.headers()["content-type"].to_str().unwrap().to_owned();
    assert!(ct.starts_with("application/problem+json"), "content type: {ct}");
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["status"], json!(501));
    assert_eq!(body["title"], "Not Implemented");
    assert_eq!(body["detail"], "restore-with-logs is not implemented");
}

/// `restore-with-logs` promised log streaming it never had and said 501
/// (P00.S06). Since P08.S01 it queues the restore of `/restore` with the
/// deployment whose log the job writes, so it no longer answers 501: for a
/// backup that does not exist it says 404, as `/restore` does.
#[tokio::test]
async fn no_fake_success_restore_with_logs_is_no_longer_501() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let (status, body) =
        call_json(&state, "POST", "/backups/any-id/restore-with-logs", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty(), "the 404 must carry a clear message: {body}");
}

/// `drop-deployment` accepted a build path it stored but never used, and
/// answered success. `POST /applications/{id}/upload` replaced it (SRC-006):
/// a request that carries no archive must be refused, never answered with a
/// deploy it did not start.
#[tokio::test]
async fn no_fake_success_upload_without_an_archive_is_refused() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let (status, body) = call(&state, "POST", "/applications/any-id/upload").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty(), "the 400 must carry a clear message: {body}");
}

/// `POST /settings/gpu/setup` answered `200 "GPU passthrough configured"`
/// for work that never happens: the handler computed a passthrough config
/// in-process (a pure function over container env vars and device requests)
/// and threw it away — no container, host or database was touched. It must
/// say 501 until server-side GPU provisioning actually exists (RUN-029).
#[tokio::test]
async fn no_fake_success_gpu_setup_returns_501() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let (status, body) = call_json(&state, "POST", "/settings/gpu/setup", json!({})).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty(), "the 501 must carry a clear message: {body}");
}

/// The GitHub token refresh acknowledged the request while refreshing
/// nothing. It must say 501 until the OAuth refresh is wired (P10).
#[tokio::test]
async fn no_fake_success_github_refresh_token_returns_501() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let (status, body) = call(&state, "POST", "/github/refresh-token").await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty(), "the 501 must carry a clear message: {body}");
}

/// `validate` used the LOCAL Docker daemon's ping as the remote server's
/// Docker check, so a remote server came back `valid: true` from a local
/// ping. It must never claim the remote Docker leg.
#[tokio::test]
async fn no_fake_success_remote_server_validate_never_valid_from_local_ping() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;

    // A live TCP listener proves the SSH leg genuinely passes; the Docker
    // leg must still not be claimed from the local daemon.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let live_port = listener.local_addr().unwrap().port();

    let org = new_organization(&state).await;
    insert_server(&state, "srv-remote", "127.0.0.1", i32::from(live_port), &org).await;

    let (status, body) = call(&state, "POST", "/servers/srv-remote/validate").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ssh"], json!(true), "the SSH check itself must still run: {body}");
    assert!(
        body["docker"].is_null(),
        "a remote server's Docker must never be reported from the local daemon: {body}"
    );
    assert_eq!(
        body["valid"],
        json!(false),
        "a remote server can never be fully valid until remote Docker checks land: {body}"
    );

    // An unreachable SSH port is reported as such — still never valid.
    insert_server(&state, "srv-dead", "127.0.0.1", 1, &org).await;
    let (status, body) = call(&state, "POST", "/servers/srv-dead/validate").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ssh"], json!(false), "{body}");
    assert_eq!(body["valid"], json!(false), "{body}");
}

/// The compose `project_id` filter is actually applied. Its runtime proof was
/// promised by P01.S01: on the old SQLite harness the compose entity's
/// `watch_paths: Option<Vec<String>>` Array column could not be bound at all,
/// so compose rows could neither be inserted nor read, and the filter (which
/// used to be silently ignored) could not be exercised end to end.
#[tokio::test]
async fn an_accepted_compose_project_id_filter_scopes_the_listing() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;

    let (status, org) = call_json(
        &state,
        "POST",
        "/organizations",
        json!({"name": "Filter Org", "owner_id": "test-admin-user-id"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_id = org["id"].as_str().unwrap();

    let (status, project_a) =
        call_json(&state, "POST", "/projects", json!({"name": "A", "organization_id": org_id}))
            .await;
    assert_eq!(status, StatusCode::OK, "{project_a}");
    let (status, project_b) =
        call_json(&state, "POST", "/projects", json!({"name": "B", "organization_id": org_id}))
            .await;
    assert_eq!(status, StatusCode::OK, "{project_b}");

    let (status, body) = call_json(
        &state,
        "POST",
        "/compose",
        json!({"name": "stack-a", "project_id": project_a["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call_json(
        &state,
        "POST",
        "/compose",
        json!({"name": "stack-b", "project_id": project_b["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) =
        call(&state, "GET", &format!("/compose?project_id={}", project_a["id"].as_str().unwrap()))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stacks = body["data"].as_array().unwrap();
    assert_eq!(stacks.len(), 1, "project A must see only its stack: {stacks:?}");
    assert_eq!(stacks[0]["name"], "stack-a");
}

/// Router source must carry no `stub` / `placeholder` / `for now` markers
/// beyond the explicit allow-list below. The allow-list must shrink: a file
/// matching fewer lines than allowed is as much a failure as an unlisted
/// match, so entries are deleted as the code gets honest.
#[test]
fn no_fake_success_router_source_has_no_untracked_stub_markers() {
    const TRACKED: [&str; 3] = ["stub", "placeholder", "for now"];

    /// Explicit allow-list: (path under `src/routers`, allowed matching lines).
    const ALLOWED: &[(&str, usize)] = &[];

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routers");
    let mut problems: Vec<String> = Vec::new();
    let mut matched: Vec<(String, usize)> = Vec::new();

    let mut files = Vec::new();
    collect_rs_files(&root, &mut files);
    files.sort();
    for path in files {
        let rel = path.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let matching_lines: Vec<&str> = text
            .lines()
            .filter(|line| {
                let lower = line.to_lowercase();
                TRACKED.iter().any(|word| lower.contains(word))
            })
            .collect();
        let hits = matching_lines.len();
        if hits > 0 {
            match ALLOWED.iter().find(|(f, _)| *f == rel) {
                Some((_, allowed_hits)) if hits == *allowed_hits => {}
                Some((_, allowed_hits)) => problems.push(format!(
                    "{rel}: {hits} matching lines, allow-list says {allowed_hits} — shrink the allow-list"
                )),
                None => problems.push(format!(
                    "{rel}: {hits} matching lines, none allow-listed:\n{}",
                    matching_lines
                        .iter()
                        .map(|l| format!("  {l}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )),
            }
            matched.push((rel, hits));
        }
    }

    for (file, _) in ALLOWED {
        if !matched.iter().any(|(f, _)| f == file) {
            problems.push(format!("{file}: stale allow-list entry — delete it"));
        }
    }

    assert!(
        problems.is_empty(),
        "stub markers in router source (tracked words: {TRACKED:?}):\n{}",
        problems.join("\n")
    );
}

fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read dir {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

async fn insert_server(state: &AppState, id: &str, ip: &str, port: i32, org: &str) {
    use oxploy_infra::db::entities::{enums, server};
    let now = chrono::Utc::now().naive_utc().to_string();
    let srv = server::ActiveModel {
        server_id: Set(id.to_string()),
        name: Set(format!("server {id}")),
        description: Set(None),
        ip_address: Set(ip.to_string()),
        port: Set(port),
        username: Set("root".to_string()),
        app_name: Set(format!("oxploy-{id}")),
        enable_docker_cleanup: Set(false),
        created_at: Set(now.clone()),
        organization_id: Set(org.to_string()),
        updated_at: Set(now),
        server_status: Set(enums::ServerStatus::Active),
        server_type: Set(enums::ServerTypeEnum::Deploy),
        command: Set(String::new()),
        ssh_key_id: Set(None),
        metrics_config: Set(serde_json::json!({})),
        builds_concurrency: Set(1),
        deployment_queue_limit: Set(25),
        jump_server_id: Set(None),
        runtime_target: Set("swarm".to_string()),
        sysbox_installed: Set(false),
        proxy_type: Set("traefik".to_string()),
        wildcard_domain: Set(None),
        cloudflare_tunnel_token: Set(None),
        cloudflare_tunnel_ssh_hostname: Set(None),
        cloudflare_tunnel_id: Set(None),
        cloudflare_tunnel_account_id: Set(None),
        cloudflare_tunnel_dns_provider_id: Set(None),
        patch_check_result: Set(None),
        patch_check_error: Set(None),
        patch_checked_at: Set(None),
        terminal_enabled: Set(true),
        terminal_allowed_ips: Set(None),
        cloud_provider: Set(None),
        cloud_provider_token_id: Set(None),
        cloud_provider_server_id: Set(None),
        cloud_region: Set(None),
        cloud_size: Set(None),
        cloud_image: Set(None),
        cloud_init_script_id: Set(None),
        cloud_provision_status: Set(None),
        cloud_provision_error: Set(None),
        cloud_status: Set(None),
        cloud_status_checked_at: Set(None),
        agent_token_hash: Set(None),
        agent_token_issued_at: Set(None),
        agent_panel_url: Set(None),
        agent_interval_secs: Set(
            i32::try_from(oxploy_domain::agent::DEFAULT_INTERVAL_SECS).unwrap_or(10)
        ),
        agent_last_push_at: Set(None),
        agent_version: Set(None),
        log_drain: Set(None),
        telemetry_provider_ids: Set(None),
        transport: Set("ssh".to_string()),
        transport_connected_at: Set(None),
        mesh_ip: Set(None),
        mesh_public_key: Set(None),
        mesh_enabled: Set(false),
        is_worker: Set(false),
        worker_enrolled_at: Set(None),
    };
    srv.insert(&state.db).await.unwrap();
}

/// Enterprise endpoints (license, whitelabel), in the DEFAULT build since
/// IAM-025 (P14.S02) removed the cloud gate.
///
/// REP-006 proved these answer `501` in source only, because the `cloud`
/// feature did not compile (REP-023). P00.S11 made the feature compile and
/// proved the same honesty on the wire; IAM-025 moved the routes into every
/// build, so these gates run with no feature turned on.
mod enterprise_endpoints {
    use super::*;
    use oxploy_test_support::skip_without_database;

    /// License activation has no license server to validate against
    /// (decision O-2), so it must say `501`, never pretend the key was taken.
    #[tokio::test]
    async fn license_activation_answers_501() {
        if skip_without_database().await {
            return;
        }
        let state = state().await;
        let (status_code, body) = call(&state, "POST", "/license/activate").await;
        assert_eq!(status_code, StatusCode::NOT_IMPLEMENTED, "{body}");
        let detail = body["detail"].as_str().unwrap_or_default();
        assert!(!detail.is_empty(), "the 501 must carry a clear message: {body}");
    }

    /// With no activation path, the license status must report the honest
    /// unlicensed state instead of a tier nobody granted.
    #[tokio::test]
    async fn license_status_is_honestly_unlicensed() {
        if skip_without_database().await {
            return;
        }
        let state = state().await;
        let (status_code, body) = call(&state, "GET", "/license").await;
        assert_eq!(status_code, StatusCode::OK, "{body}");
        assert_eq!(body["licensed"], json!(false), "{body}");
        assert_eq!(body["tier"], json!("free"), "{body}");
        assert!(body["license_key"].is_null(), "{body}");
    }

    /// Whitelabel logo upload is implemented (P14.S09): the endpoint now
    /// validates and stores a real file, so the old honest `501` is gone. A
    /// body that is not `multipart/form-data` is refused by extraction
    /// (`400`), and a multipart body carrying no file part gets a clear
    /// `400` — never a fake success that stores nothing.
    #[tokio::test]
    async fn whitelabel_logo_upload_refuses_non_multipart_body() {
        if skip_without_database().await {
            return;
        }
        let state = state().await;
        let (status_code, body) = call(&state, "POST", "/whitelabel/logo").await;
        assert_eq!(status_code, StatusCode::BAD_REQUEST, "{body}");
    }
    /// P17.S28 (UI-046): with no daemon to ask, POST /settings/reload-server
    /// answers an error, never the ok it used to give whatever happened.
    #[tokio::test]
    async fn reload_server_without_daemon_answers_error_not_ok() {
        if skip_without_database().await {
            return;
        }
        let mut state = state().await;
        let dead_docker = oxploy_infra::docker::DockerClient::connect_without_daemon()
            .expect("the discard-port client always constructs");
        state.set_local_docker(dead_docker);
        let (status, body) = call(&state, "POST", "/settings/reload-server").await;
        assert_ne!(status, StatusCode::OK, "reload-server must not answer ok: {body}");
        assert!(status.is_server_error() || status.is_client_error(), "status {status}: {body}");
        assert_ne!(body["status"], json!("ok"), "no ok may be claimed: {body}");
    }
}

/// Stripe billing endpoints — the one feature still gated (`billing`,
/// decision O-2, P19.S01 decides their fate).
///
/// The signed-webhook leg (a correctly signed event still getting `501`
/// because no processing exists) needs `STRIPE_WEBHOOK_SECRET` set in the
/// process, which edition-2024 only allows through `unsafe` `set_var`; its
/// signature machinery is proven by `stripe_signature_tests` in
/// `routers/mod.rs`, which run in every build.
#[cfg(feature = "billing")]
mod billing_endpoints {
    use super::*;
    use oxploy_test_support::skip_without_database;

    /// Every Stripe billing endpoint must answer `501` problem+json: there
    /// are no subscriptions, plans, checkout URLs, portal sessions or
    /// invoices to report (decision O-2), and inventing any would be a fake
    /// success.
    #[tokio::test]
    async fn stripe_endpoints_answer_501() {
        if skip_without_database().await {
            return;
        }
        let state = state().await;
        for (method, uri) in [
            ("GET", "/billing/subscription"),
            ("GET", "/billing/plans"),
            ("POST", "/billing/checkout"),
            ("POST", "/billing/portal"),
            ("GET", "/billing/invoices"),
        ] {
            let (status_code, body) = call(&state, method, uri).await;
            assert_eq!(status_code, StatusCode::NOT_IMPLEMENTED, "{method} {uri}: {body}");
            let detail = body["detail"].as_str().unwrap_or_default();
            assert!(
                !detail.is_empty(),
                "{method} {uri}: the 501 must carry a clear message: {body}"
            );
        }
    }

    /// The webhook must fail CLOSED with no signature — never acknowledge an
    /// unauthenticated event. Sent through the real rate-limited builder.
    #[tokio::test]
    async fn stripe_webhook_without_signature_fails_closed() {
        if skip_without_database().await {
            return;
        }
        let state = state().await;
        let app = routers::build_api_v1(&state).with_state(state.clone());
        let req = Request::builder()
            .method("POST")
            .uri("/billing/webhook")
            .header("content-type", "application/json")
            .header("x-forwarded-for", "127.0.0.1")
            .body(Body::from(r#"{"type":"checkout.session.completed"}"#.to_string()))
            .unwrap();
        let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
}
