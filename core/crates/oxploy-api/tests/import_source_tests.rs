#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P18.S06: importers for Dokploy and Coolify (REL-007, REL-008).
//!
//! A stub source server (the shapes are the ones the Temps importers
//! captured from live instances) answers the read calls, and the tests
//! drive the real panel against real Postgres: preview lists what would be
//! created without values or tokens, import creates the project, apps,
//! env vars, domain and database, and the source only ever sees GETs.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const AUTH_TOKEN: &str = "test-session-token-for-integration-tests";
const TOKEN: &str = "source-api-token-123";

async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 4_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    setup_auth(&db).await;
    AppState::new_test(db)
}

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    use sea_orm::{ActiveModelTrait, Set};
    let now = Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string()),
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
    }
    .insert(db)
    .await
    .expect("failed to create test admin user");
    let token_hash = hash_session_token(AUTH_TOKEN);
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("test-session-id".to_string()),
        user_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string()),
        token: Set(token_hash),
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
    .expect("failed to create test session");
}

async fn post(state: AppState, uri: &str, body: Value) -> (StatusCode, String) {
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    (status, body_text(resp.into_body()).await)
}

async fn get(state: AppState, uri: &str) -> (StatusCode, String) {
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state);
    let req = Request::builder()
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    (status, body_text(resp.into_body()).await)
}

fn dokploy_body(path: &str) -> Option<Value> {
    if path.starts_with("/api/project.all") {
        Some(json!([{
            "projectId": "p1", "name": "shop",
            "environments": [{
                "environmentId": "e1", "name": "production", "isDefault": true,
                "applications": [{"applicationId": "a1"}, {"applicationId": "a2"}],
                "postgres": [{"postgresId": "pg1"}],
                "compose": [{"composeId": "c1", "name": "stack"}]
            }]
        }]))
    } else if path.contains("applicationId=a1") {
        Some(json!({
            "applicationId": "a1", "name": "web", "appName": "web",
            "sourceType": "docker", "dockerImage": "nginx:1.29",
            "env": "MODE=prod\nSECRET=hunter2",
            "domains": [{"host": "shop.example.com", "https": true, "path": "/", "port": 80}]
        }))
    } else if path.contains("applicationId=a2") {
        Some(json!({
            "applicationId": "a2", "name": "api", "appName": "api",
            "sourceType": "git", "customGitUrl": "https://github.com/example/shop-api.git",
            "customGitBranch": "main", "buildType": "dockerfile", "env": ""
        }))
    } else if path.contains("postgresId=pg1") {
        Some(json!({
            "postgresId": "pg1", "name": "shop-db", "appName": "shop-db",
            "databaseName": "shop", "databaseUser": "shopper",
            "databasePassword": "pgpass", "dockerImage": "postgres:16-alpine"
        }))
    } else {
        None
    }
}

fn coolify_body(path: &str) -> Option<Value> {
    if path == "/api/v1/projects" {
        Some(json!([{"uuid": "proj-1", "name": "coolshop"}]))
    } else if path == "/api/v1/projects/proj-1" {
        Some(json!({"uuid": "proj-1", "name": "coolshop",
            "environments": [{"id": 7, "name": "production", "uuid": "env-1"}]}))
    } else if path == "/api/v1/applications" {
        Some(json!([
            {"uuid": "app-1", "name": "web", "environment_id": 7,
             "build_pack": "dockerimage", "docker_registry_image_name": "nginx",
             "docker_registry_image_tag": "1.29", "fqdn": "https://cool.example.com",
             "ports_exposes": "80"},
            {"uuid": "app-2", "name": "api", "environment_id": 7,
             "git_repository": "https://github.com/example/cool-api.git",
             "git_branch": "main", "build_pack": "dockerfile"}
        ]))
    } else if path == "/api/v1/applications/app-1/envs" {
        Some(json!([{"key": "MODE", "value": "prod", "real_value": "prod", "is_preview": false}]))
    } else if path == "/api/v1/applications/app-2/envs" {
        Some(json!([]))
    } else if path == "/api/v1/databases" {
        Some(json!([{"uuid": "db-1", "name": "pg", "database_type": "standalone-postgresql",
            "image": "postgres:16-alpine", "environment_id": 7,
            "postgres_user": "cooluser", "postgres_db": "coolapp"}]))
    } else {
        None
    }
}

/// A stub source server: records every request line and auth header, answers
/// canned JSON, and refuses a token that is not "source-api-token-123".
async fn stub_source(kind: &str) -> (String, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen_task = seen.clone();
    let kind = kind.to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            let seen = seen_task.clone();
            let kind = kind.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = text.lines().next().unwrap_or("").to_string();
                seen.lock()
                    .unwrap()
                    .push(format!("{first} auth={}", header_of(&text, "authorization")));
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                let authed = text.to_lowercase().contains(TOKEN)
                    || text.contains("Bearer source-api-token-123");
                let (status, body) = if authed {
                    (if kind == "dokploy" { dokploy_body(&path) } else { coolify_body(&path) })
                        .map_or_else(
                            || (404, "{\"error\":\"no such path\"}".to_string()),
                            |v| (200, v.to_string()),
                        )
                } else {
                    (401, "{\"error\":\"unauthorized\"}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), seen)
}

fn header_of(text: &str, name: &str) -> String {
    text.lines().find(|line| line.to_lowercase().starts_with(name)).unwrap_or("").to_string()
}

#[tokio::test]
async fn dokploy_preview_lists_without_values_or_token() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (base, seen) = stub_source("dokploy").await;
    let (status, body) = post(
        state.clone(),
        "/imports/preview",
        json!({"source_type": "dokploy", "base_url": base, "token": TOKEN}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview failed: {body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let projects = v["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["name"], "shop");
    let apps = projects[0]["applications"].as_array().unwrap();
    assert_eq!(apps.len(), 2, "apps: {apps:?}");
    let web = apps.iter().find(|a| a["name"] == "web").unwrap();
    assert_eq!(web["source"]["kind"], "docker_image");
    assert_eq!(web["source"]["image"], "nginx:1.29");
    assert_eq!(web["env_names"], json!(["MODE", "SECRET"]));
    assert_eq!(web["domains"][0]["host"], "shop.example.com");
    let dbs = projects[0]["databases"].as_array().unwrap();
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0]["kind"], "postgres");
    assert!(!body.contains("hunter2"), "preview leaked an env value: {body}");
    assert!(!body.contains(TOKEN), "preview leaked the token: {body}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|line| line.starts_with("GET ")), "source saw a write: {seen:?}");
}

#[tokio::test]
async fn dokploy_import_creates_project_app_env_domain_and_database() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (base, seen) = stub_source("dokploy").await;
    let (status, body) = post(
        state.clone(),
        "/imports",
        json!({"source_type": "dokploy", "base_url": base, "token": TOKEN, "deploy": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import failed: {body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["failures"], json!([]), "import: {body}");
    let app_count =
        v["applications"].as_array().unwrap().iter().filter(|a| a["id"].is_string()).count();
    assert_eq!(app_count, 2, "applications: {body}");
    assert_eq!(v["databases"].as_array().unwrap().len(), 1, "databases: {body}");
    let web_id = v["applications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["source_name"] == "web")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = get(state.clone(), &format!("/applications/{web_id}/env-vars")).await;
    assert_eq!(status, StatusCode::OK, "env-vars: {body}");
    assert!(body.contains("MODE"), "MODE missing: {body}");
    let (status, body) = get(state.clone(), "/domains").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("shop.example.com"), "domain missing: {body}");
    let (status, body) = get(state.clone(), "/postgres").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("shop-db"), "postgres missing: {body}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|line| line.starts_with("GET ")), "source saw a write: {seen:?}");
    assert!(!body.contains(TOKEN));
}

#[tokio::test]
async fn coolify_preview_and_import() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (base, seen) = stub_source("coolify").await;
    let (status, body) = post(
        state.clone(),
        "/imports/preview",
        json!({"source_type": "coolify", "base_url": base, "token": TOKEN}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview failed: {body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["projects"][0]["name"], "coolshop");
    assert_eq!(v["projects"][0]["applications"].as_array().unwrap().len(), 2);
    assert_eq!(v["projects"][0]["databases"].as_array().unwrap().len(), 1);

    let (status, body) = post(
        state.clone(),
        "/imports",
        json!({"source_type": "coolify", "base_url": base, "token": TOKEN, "deploy": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import failed: {body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["failures"], json!([]), "import: {body}");
    assert_eq!(v["applications"].as_array().unwrap().len(), 2, "apps: {body}");
    assert_eq!(v["databases"].as_array().unwrap().len(), 1, "dbs: {body}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|line| line.starts_with("GET ")), "source saw a write: {seen:?}");
}

#[tokio::test]
async fn import_with_a_bad_source_token_fails_without_echoing_it() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (base, _) = stub_source("dokploy").await;
    let (status, body) = post(
        state.clone(),
        "/imports/preview",
        json!({"source_type": "dokploy", "base_url": base, "token": "wrong-token-999"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "status: {status} body: {body}");
    assert!(!body.contains("wrong-token-999"), "token echoed: {body}");
}
