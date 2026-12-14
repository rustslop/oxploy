#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! An edit of a Git-backed compose, committed back (CMP-020, P06.S06):
//! `POST /compose/{id}/commit` clones the compose's repository, writes the
//! file, commits and pushes, so the edit appears as a commit in the
//! repository itself — here a local bare repository on this host.

use std::process::Command;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::ActiveModelTrait;
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-compose-commit-tests";

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::Set;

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

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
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
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

async fn project_id(state: &AppState) -> String {
    let (status, user) = send(
        state,
        "POST",
        "/users",
        Some(json!({"email":"owner@example.com","password":"secret123"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{user}");
    let owner = user["id"].as_str().unwrap();
    let (status, org) =
        send(state, "POST", "/organizations", Some(json!({"name":"Org","owner_id":owner}))).await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org = org["id"].as_str().unwrap();
    let (status, project) = send(
        state,
        "POST",
        "/projects",
        Some(json!({"name":"Commit Project","organization_id":org})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    project["id"].as_str().unwrap().to_owned()
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A local bare repository holding one compose file on `main`.
fn bare_repo() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    let bare = root.path().join("bare.git");
    std::fs::create_dir(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["config", "user.email", "test@example.com"]);
    git(&work, &["config", "user.name", "Test"]);
    std::fs::write(work.join("docker-compose.yml"), "services:\n  web:\n    image: busybox:1.37\n")
        .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "initial"]);
    git(root.path(), &["clone", "-q", "--bare", work.to_str().unwrap(), bare.to_str().unwrap()]);
    git(&bare, &["config", "http.receivepack", "true"]);
    root
}

/// Serve the directory holding the bare repository over smart HTTP with
/// `git http-backend`, so a clone and a push both go through the URL the
/// compose holds — the paths a local filesystem URL would not take.
async fn serve_bare(root: &std::path::Path) -> String {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::response::Response;
    use std::io::Write as _;

    let exec_path = {
        let out = Command::new("git").args(["--exec-path"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let backend = format!("{exec_path}/git-http-backend");
    let root = root.to_path_buf();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let root = root.clone();
        let backend = backend.clone();
        async move {
            let (parts, body) = req.into_parts();
            let bytes = axum::body::to_bytes(body, 64 * 1024 * 1024).await.unwrap_or_default();
            let mut cmd = Command::new(&backend);
            cmd.env("GIT_PROJECT_ROOT", &root)
                .env("GIT_HTTP_EXPORT_ALL", "1")
                .env("PATH_INFO", parts.uri.path())
                .env("REQUEST_METHOD", parts.method.as_str())
                .env("QUERY_STRING", parts.uri.query().unwrap_or_default())
                .env(
                    "CONTENT_TYPE",
                    parts
                        .headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default(),
                )
                .env("REMOTE_ADDR", "127.0.0.1")
                .env(
                    "HTTP_GIT_PROTOCOL",
                    parts
                        .headers
                        .get("git-protocol")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default(),
                )
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut child = cmd.spawn().unwrap();
            child.stdin.take().unwrap().write_all(&bytes).unwrap();
            let out = child.wait_with_output().unwrap();
            let raw = out.stdout;
            let split = raw
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|i| (i, 4))
                .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2)))
                .unwrap_or((raw.len(), 0));
            let head = String::from_utf8_lossy(&raw[..split.0]).into_owned();
            let mut status = StatusCode::OK;
            let mut content_type = "application/octet-stream".to_owned();
            for line in head.lines() {
                if let Some(v) = line.strip_prefix("Status:") {
                    if let Ok(code) =
                        v.trim().split_whitespace().next().unwrap_or_default().parse::<u16>()
                    {
                        status =
                            StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                    }
                } else if let Some(v) = line.to_lowercase().strip_prefix("content-type:") {
                    content_type = v.trim().to_owned();
                }
            }
            Response::builder()
                .status(status)
                .header("content-type", content_type)
                .body(Body::from(raw[split.0 + split.1..].to_vec()))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://127.0.0.1:{port}/bare.git")
}

#[tokio::test]
async fn compose_commit_pushes_the_edit_as_a_commit_to_a_local_repository() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let project = project_id(&state).await;
    let root = bare_repo();
    let bare = root.path().join("bare.git");
    let served_url = serve_bare(root.path()).await;
    let (status, compose) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "committed", "project_id": project, "compose_source_type": "git",
            "custom_git_url": served_url, "custom_git_branch": "main",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{compose}");
    let id = compose["id"].as_str().unwrap().to_owned();

    let edited = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"60\"]\n";
    let (status, answer) = send(
        &state,
        "POST",
        &format!("/compose/{id}/commit"),
        Some(json!({
            "path": "docker-compose.yml", "content": edited, "message": "sleep the web service",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let subject = git(&bare, &["log", "-1", "--format=%s", "main"]);
    assert_eq!(subject.trim(), "sleep the web service");
    let shown = git(&bare, &["show", "main:docker-compose.yml"]);
    assert_eq!(shown, edited);

    // A raw compose has no repository to commit to.
    let (status, raw) = send(
        &state,
        "POST",
        "/compose",
        Some(json!({
            "name": "rawone", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services: {}\n",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    let raw_id = raw["id"].as_str().unwrap();
    let (status, _answer) = send(
        &state,
        "POST",
        &format!("/compose/{raw_id}/commit"),
        Some(json!({"content": edited})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
