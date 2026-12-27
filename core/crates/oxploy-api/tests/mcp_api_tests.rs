#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P16.S06: the MCP server over JSON-RPC at POST /mcp.
//!
//! Acceptance: an MCP client lists and calls tools; a read token cannot
//! call a write tool; with the toggle off, write tools are absent.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "mcp-admin-session-token";
const ADMIN_USER: &str = "mcp-admin-user";
const READ_KEY: &str = "oxploy_mcpreadkey0001";
const WRITE_KEY: &str = "oxploy_mcpwritekey001";

async fn insert_user(db: &sea_orm::DatabaseConnection) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(ADMIN_USER.to_string()),
        first_name: Set("Mcp".to_string()),
        last_name: Set("Admin".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("mcp-admin@test".to_string()),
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
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("mcp-admin-session".to_string()),
        user_id: Set(ADMIN_USER.to_string()),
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

async fn insert_api_key(db: &sea_orm::DatabaseConnection, id: &str, raw: &str, scopes: Value) {
    let now = chrono::Utc::now().naive_utc();
    let body = raw.strip_prefix("oxploy_").unwrap();
    let prefix = &body[..8];
    oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(id.to_string()),
        name: Set(Some(id.to_string())),
        start: Set(Some(prefix.to_string())),
        prefix: Set(Some(prefix.to_string())),
        key: Set(oxploy_auth::hash_api_key(raw)),
        config_id: Set("default".to_string()),
        reference_id: Set(ADMIN_USER.to_string()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(None),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
        scopes: Set(Some(scopes)),
        legacy_root_warning: Set(false),
        limit_projects: Set(None),
        limit_services: Set(None),
        expiration_warning_sent_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db).await;
    insert_api_key(&db, "mcp-read-key", READ_KEY, json!(["read"])).await;
    insert_api_key(&db, "mcp-write-key", WRITE_KEY, json!(["write"])).await;
    AppState::new_test(db)
}

fn parse_body(text: &str) -> Value {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return v;
    }
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data: ")
            && let Ok(v) = serde_json::from_str::<Value>(data)
        {
            return v;
        }
    }
    json!({"_raw": text})
}

async fn rpc(state: &AppState, key: Option<&str>, payload: Value) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("accept", "application/json")
        .header("content-type", "application/json");
    if let Some(key) = key {
        builder = builder.header("authorization", format!("Bearer {key}"));
    }
    let req = builder.body(Body::from(payload.to_string())).unwrap();
    let resp = tower::ServiceExt::oneshot(oxploy_api::app(state.clone()), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    (status, parse_body(&String::from_utf8_lossy(&bytes)))
}

async fn call(
    state: AppState,
    key: &str,
    id: u64,
    method: &str,
    params: Value,
) -> (StatusCode, Value) {
    let payload = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    rpc(&state, Some(key), payload).await
}

fn tool_names(value: &Value) -> Vec<String> {
    value["result"]["tools"].as_array().map_or_default(|tools| {
        tools.iter().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect()
    })
}

async fn session_json(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={ADMIN_TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let app = oxploy_api::routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    (status, parse_body(&String::from_utf8_lossy(&bytes)))
}

#[tokio::test]
async fn mcp_initialize_tools_list_and_read_call_with_read_token() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let (status, body) = rpc(&state, None, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let (status, body) = call(state.clone(), READ_KEY, 1, "initialize", json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["protocolVersion"], json!("2025-03-26"), "{body}");
    assert_eq!(body["result"]["serverInfo"]["name"], json!("oxploy"), "{body}");

    let (status, body) = call(state.clone(), READ_KEY, 2, "ping", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["result"].is_object(), "{body}");

    let (status, body) = call(state.clone(), READ_KEY, 3, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        tool_names(&body),
        vec![
            "search_api_operations".to_owned(),
            "describe_api_operation".to_owned(),
            "call_read_operation".to_owned()
        ],
        "{body}"
    );

    let (status, body) = call(state.clone(), READ_KEY, 4, "tools/call", json!({"name":"search_api_operations","arguments":{"query":"projects","kind":"read","limit":5}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ops = body["result"]["structuredContent"]["operations"].as_array().expect("operations");
    assert!(ops.iter().any(|op| op["path"] == "/projects" && op["method"] == "GET"), "{body}");

    let (status, body) = call(
        state.clone(),
        READ_KEY,
        5,
        "tools/call",
        json!({"name":"describe_api_operation","arguments":{"path":"/projects","method":"get"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["result"]["content"][0]["text"].as_str().unwrap_or_default().contains("/projects"),
        "{body}"
    );

    let (status, body) = call(
        state.clone(),
        READ_KEY,
        6,
        "tools/call",
        json!({"name":"call_read_operation","arguments":{"path":"/projects"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["structuredContent"]["status"], json!(200), "{body}");
    assert!(body["result"]["structuredContent"]["body"]["data"].is_array(), "{body}");

    // A read token cannot call the write tool.
    let (status, body) = call(state.clone(), READ_KEY, 7, "tools/call", json!({"name":"call_write_operation","arguments":{"method":"post","path":"/projects","body":{}}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["error"]["code"], json!(-32602), "{body}");
    assert!(
        body["error"]["message"].as_str().unwrap_or_default().contains("call_write_operation"),
        "{body}"
    );
}

#[tokio::test]
async fn mcp_write_tool_needs_toggle_and_write_scope() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let (status, org) = session_json(
        &state,
        "POST",
        "/organizations",
        json!({"name":"Mcp Org","owner_id":ADMIN_USER}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_id = org["id"].as_str().unwrap().to_owned();

    // Toggle off (default): even a write token has no write tool.
    let (status, body) = call(state.clone(), WRITE_KEY, 1, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!tool_names(&body).iter().any(|n| n == "call_write_operation"), "{body}");
    let (status, body) = call(state.clone(), WRITE_KEY, 2, "tools/call", json!({"name":"call_write_operation","arguments":{"method":"post","path":"/projects","body":{"name":"Nope","organization_id":org_id}}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["error"]["code"].is_number(), "{body}");

    // Turn the toggle on as the admin.
    let (status, body) =
        session_json(&state, "PUT", "/settings/mcp", json!({"enabled":true})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["is_mcp_write_enabled"], json!(true), "{body}");

    // Read token still has no write tool.
    let (status, body) = call(state.clone(), READ_KEY, 3, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!tool_names(&body).iter().any(|n| n == "call_write_operation"), "{body}");

    // Write token now lists it and can create a project through it.
    let (status, body) = call(state.clone(), WRITE_KEY, 4, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(tool_names(&body).iter().any(|n| n == "call_write_operation"), "{body}");

    let (status, body) = call(state.clone(), WRITE_KEY, 5, "tools/call", json!({"name":"call_write_operation","arguments":{"method":"post","path":"/projects","body":{"name":"MCP Made Project","organization_id":org_id}}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["structuredContent"]["status"], json!(200), "{body}");
    assert_eq!(
        body["result"]["structuredContent"]["body"]["name"],
        json!("MCP Made Project"),
        "{body}"
    );
}
