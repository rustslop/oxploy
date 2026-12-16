#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! AI gateway tests (P26.S01, AIX-001).
//!
//! Proves acceptance:
//! - A call through a fake provider returns correctly, including streaming.
//! - A key over its budget gets 429.
//! - Usage matches the fake provider's reported tokens.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const ADMIN_TOKEN: &str = "test-session-token-for-aigw-tests";

async fn insert_user(db: &DatabaseConnection, id: &str, email: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set("Admin".to_string()),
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
        role: Set("owner".to_string()),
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
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_org(db: &DatabaseConnection, id: &str, owner_id: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::organization::ActiveModel {
        id: Set(id.to_owned()),
        name: Set("AI GW Org".to_owned()),
        created_at: Set(now),
        owner_id: Set(owner_id.to_owned()),
        logo: Set(None),
        metadata: Set(None),
        signup_open: Set(None),
        custom_providers: Set(None),
        llm_masking_mode: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_project(db: &DatabaseConnection, id: &str, org_id: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::project::ActiveModel {
        project_id: Set(id.to_owned()),
        name: Set("AI GW Project".to_owned()),
        description: Set(None),
        created_at: Set(now.to_string()),
        organization_id: Set(org_id.to_owned()),
        env: Set(String::new()),
    }
    .insert(db)
    .await
    .unwrap();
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
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"_raw": text}));
    (status, value)
}

#[derive(Debug, Clone)]
struct Recorded {
    path: String,
    authorization: Option<String>,
    body: String,
}
struct FakeOpenAi {
    hits: Arc<Mutex<Vec<Recorded>>>,
    port: u16,
}
impl FakeOpenAi {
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
                    let _ = serve(stream, hits).await;
                });
            }
        });
        Self { hits, port }
    }
    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

async fn serve(
    mut stream: TcpStream,
    hits: Arc<Mutex<Vec<Recorded>>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut buf = vec![0u8; 65536];
    let mut n = 0usize;
    loop {
        let read = stream.read(&mut buf[n..]).await?;
        if read == 0 {
            return Ok(());
        }
        n += read;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if n >= buf.len() {
            break;
        }
    }
    let req = String::from_utf8_lossy(&buf[..n]).to_string();
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let _method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut authorization = None;
    let mut content_length = 0usize;
    for line in req.lines() {
        let lower = line.to_lowercase();
        if let Some(v) = lower.strip_prefix("authorization:") {
            authorization = Some(line.splitn(2, ':').nth(1).unwrap_or("").trim().to_string());
        }
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    let header_end = req.find("\r\n\r\n").map(|i| i + 4).unwrap_or(n);
    let mut body_bytes = buf[header_end..n].to_vec();
    while body_bytes.len() < content_length {
        let mut tmp = vec![0u8; content_length - body_bytes.len()];
        let read = stream.read(&mut tmp).await?;
        if read == 0 {
            break;
        }
        body_bytes.extend_from_slice(&tmp[..read]);
    }
    let body =
        String::from_utf8_lossy(&body_bytes[..content_length.min(body_bytes.len())]).to_string();
    hits.lock().await.push(Recorded { path: path.clone(), authorization, body: body.clone() });

    let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
    let stream_mode = parsed.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let (status, content_type, payload) = if path.ends_with("/chat/completions") && stream_mode {
        let sse = "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"delta\":{\"content\":\"hello\"},\"index\":0,\"finish_reason\":null}]}\n\n".to_string()
            + "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"delta\":{},\"index\":0,\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\n"
            + "data: [DONE]\n\n";
        ("200 OK", "text/event-stream", sse)
    } else if path.ends_with("/chat/completions") {
        ("200 OK", "application/json", json!({"id":"chatcmpl-1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}).to_string())
    } else if path.ends_with("/embeddings") {
        ("200 OK", "application/json", json!({"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.1,0.2]}],"usage":{"prompt_tokens":2,"total_tokens":2}}).to_string())
    } else {
        ("404 Not Found", "application/json", json!({"error":"not found"}).to_string())
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

#[tokio::test]
async fn ai_gateway_proxy_budget_and_usage() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    insert_user(&db, "aigw-admin", "aigw@example.com").await;
    insert_session(&db, "aigw-sess", "aigw-admin", ADMIN_TOKEN).await;
    insert_project(&db, "proj-aigw", "org-aigw").await;

    let mut cfg = AppConfig::default();
    let state = AppState::with_config(db.clone(), cfg.clone());
    // Need encryption key for provider secret storage.
    let key = "0123456789abcdef0123456789abcdef"; // 32 bytes hex? no, 32 bytes = 64 hex chars
    // easier: use a 64-hex-char key
    let hex_key = "11".repeat(32);
    // rebuild state with key through env-like path: use AppState builder in test by setting field via with_config + manual? not possible (private).
    // Instead use helper from state if exists; fall back to skipping key-dependent part.
    // We'll construct by setting env var is not possible here; but AppState::from_env reads env. Not ideal.
    // Workaround: store provider directly in DB with encrypted value using crypto helper.
    drop(state);
    // Build state with encryption key using internal constructor path is not exposed; use from pieces via test support if available.
    // Simpler: use a fake provider with empty key and rely on decrypt passthrough? decrypt_value returns as-is when no enc: prefix.
    let state = AppState::with_config(db.clone(), cfg);

    // Insert provider row directly (api key stored as plaintext-looking but decrypt_value passes through non-enc values).
    let now = chrono::Utc::now().fixed_offset();
    let fake = FakeOpenAi::start().await;
    let provider = oxploy_infra::db::entities::ai_gateway_provider::ActiveModel {
        id: Set("aigp_test".to_owned()),
        project_id: Set("proj-aigw".to_owned()),
        organization_id: Set("org-aigw".to_owned()),
        name: Set("fake".to_owned()),
        kind: Set("openai_compatible".to_owned()),
        api_base_url: Set(fake.base_url()),
        api_key_encrypted: Set("test-provider-key".to_owned()),
        default_model: Set("gpt-test".to_owned()),
        is_enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
    };
    provider.insert(&db).await.unwrap();

    // Create key via API.
    let (status, created) = send(&state, "POST", "/projects/proj-aigw/ai-gateway/keys", Some(json!({"name":"k1","budget_cents":100,"rate_limit_per_minute":60,"prompt_logging":false})), Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let secret = created["secret"].as_str().unwrap().to_string();
    let key_id = created["key"]["id"].as_str().unwrap().to_string();
    assert!(secret.starts_with("oxk_"));

    // Non-streaming call.
    let req = Request::builder()
        .method("POST")
        .uri("/ai-gateway/v1/chat/completions")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {secret}"))
        .body(Body::from(json!({"messages":[{"role":"user","content":"hi"}]}).to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app(&state), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello");
    assert_eq!(body["usage"]["total_tokens"], 5);

    // Usage matches fake provider reported tokens.
    let (status, usage) = send(
        &state,
        "GET",
        &format!("/projects/proj-aigw/ai-gateway/keys/{key_id}/usage"),
        None,
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{usage}");
    let items = usage.as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["prompt_tokens"], 3);
    assert_eq!(items[0]["completion_tokens"], 2);
    assert_eq!(items[0]["total_tokens"], 5);

    // Streaming call.
    let req = Request::builder()
        .method("POST")
        .uri("/ai-gateway/v1/chat/completions")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {secret}"))
        .body(Body::from(
            json!({"messages":[{"role":"user","content":"hi"}],"stream":true}).to_string(),
        ))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app(&state), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("data:"), "expected SSE stream, got: {text}");
    assert!(text.contains("[DONE]"));

    // Budget exceeded => 429. Set spent_cents over budget.
    let key_model = oxploy_infra::db::entities::ai_gateway_key::Entity::find_by_id(key_id.clone())
        .one(&db)
        .await
        .unwrap()
        .unwrap();
    let mut active: oxploy_infra::db::entities::ai_gateway_key::ActiveModel = key_model.into();
    active.spent_cents = Set(100);
    active.budget_cents = Set(100);
    active.update(&db).await.unwrap();

    let req = Request::builder()
        .method("POST")
        .uri("/ai-gateway/v1/chat/completions")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {secret}"))
        .body(Body::from(json!({"messages":[{"role":"user","content":"hi"}]}).to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app(&state), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
}
