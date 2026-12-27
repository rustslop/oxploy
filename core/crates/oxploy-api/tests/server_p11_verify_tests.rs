#![allow(clippy::unwrap_used, clippy::panic)]
//! P11 verification tests: servers, validation, delete guard and the
//! remote-servers-only setting (P11.S01), proven against a real Postgres
//! through the full API router.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::{skip_without_database, skip_without_docker};
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const AUTH_TOKEN: &str = "test-session-token-for-p11-verify-tests";

/// A valid ULID, as a real user id is: `resolve_auth_context_from_db`
/// replaces an unparseable id with a fresh ULID on every request, so a
/// readable fake id would never match the audit rows it writes.
const TEST_ADMIN_USER_ID: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

async fn setup_auth(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;
    let now = Utc::now().naive_utc();
    let user_id = TEST_ADMIN_USER_ID;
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

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send_as(state, AUTH_TOKEN, method, uri, body).await
}

async fn send_as(
    state: &AppState,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let app = routers::build_api_v1(state).with_state(state.clone());
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"));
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

async fn call(state: &AppState, method: &str, uri: &str) -> (StatusCode, Value) {
    send(state, method, uri, None).await
}

async fn call_json(state: &AppState, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send(state, method, uri, Some(body)).await
}

async fn new_organization(state: &AppState) -> String {
    let (status, org) = call_json(
        state,
        "POST",
        "/organizations",
        json!({"name": "org", "owner_id": TEST_ADMIN_USER_ID}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    org["id"].as_str().unwrap().to_owned()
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
        agent_interval_secs: Set(10),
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

async fn new_application(state: &AppState, org: &str, app_name: &str) -> String {
    let (status, project) = call_json(
        state,
        "POST",
        "/projects",
        json!({"name": format!("project for {app_name}"), "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, app) = call_json(
        state,
        "POST",
        "/applications",
        json!({"name": app_name, "project_id": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{app}");
    app["id"].as_str().unwrap().to_owned()
}

async fn set_application_server(state: &AppState, app_id: &str, server_id: Option<&str>) {
    use sea_orm::EntityTrait;
    let model = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.to_owned())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let mut active: oxploy_infra::db::entities::application::ActiveModel = model.into();
    active.server_id = Set(server_id.map(str::to_owned));
    active.update(&state.db).await.unwrap();
}

#[tokio::test]
async fn validate_unreachable_server_reports_every_check() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "srv-dead-checks", "127.0.0.1", 1, &org).await;
    let (status, body) = call(&state, "POST", "/servers/srv-dead-checks/validate").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["valid"], json!(false), "{body}");
    let checks = body["checks"].as_array().unwrap();
    let names: Vec<&str> = checks.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(
        names,
        [
            "ssh",
            "docker_version",
            "rclone",
            "swarm",
            "builders",
            "directories",
            "network",
            "sudo",
            "docker_group",
            "disk",
            "memory"
        ],
        "{body}"
    );
    assert_eq!(checks[0]["passed"], json!(false), "{body}");
    for check in &checks[1..] {
        assert_eq!(check["passed"], json!(false), "{check}");
        let detail = check["detail"].as_str().unwrap_or_default();
        assert!(detail.starts_with("not checked"), "check must say it was not run: {check}");
    }
}

#[tokio::test]
async fn delete_server_with_an_application_is_409_and_names_it() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "srv-guarded", "127.0.0.1", 22, &org).await;
    let app_id = new_application(&state, &org, "guarded-app").await;
    set_application_server(&state, &app_id, Some("srv-guarded")).await;
    let (status, body) = call(&state, "DELETE", "/servers/srv-guarded").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("guarded-app"), "the 409 must name the application: {detail}");
    assert!(detail.contains("applications"), "the 409 must list by kind: {detail}");
    let (status, body) = call(&state, "GET", "/servers/srv-guarded").await;
    assert_eq!(status, StatusCode::OK, "the guarded server must survive: {body}");
}

#[tokio::test]
async fn remote_servers_only_refuses_a_local_deploy() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    let app_id = new_application(&state, &org, "local-app").await;
    set_application_server(&state, &app_id, None).await;
    let (status, body) =
        call_json(&state, "PATCH", "/settings", json!({"remote_servers_only": true})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["remote_servers_only"], json!(true), "{body}");
    let (status, body) = call(&state, "POST", &format!("/applications/{app_id}/deploy")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("remote servers only"), "the refusal must say why: {detail}");
}

#[tokio::test]
async fn security_tools_answer_on_the_local_host() {
    if skip_without_docker().await {
        return;
    }
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "local", "127.0.0.1", 22, &org).await;
    let (status, body) = call(&state, "GET", "/servers/local/security/fail2ban").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["installed"].is_boolean(), "{body}");
    if body["installed"] == json!(false) {
        let message = body["message"].as_str().unwrap_or_default();
        assert!(!message.is_empty(), "a host without fail2ban must say so: {body}");
    }
    let (status, body) = call_json(
        &state,
        "POST",
        "/servers/local/security/fail2ban/ban",
        json!({"ip": "not-an-ip"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call(&state, "GET", "/servers/local/security/exposed-ports").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["ports"].is_array(), "{body}");
    for port in body["ports"].as_array().unwrap() {
        for address in port["addresses"].as_array().unwrap() {
            let address = address.as_str().unwrap_or_default();
            assert!(!address.starts_with("127."), "loopback must be left out: {port}");
            assert_ne!(address, "::1", "loopback must be left out: {port}");
        }
    }
    let (status, body) = call(&state, "GET", "/servers/local/security/activity").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["active_sessions"].is_array(), "{body}");
    assert!(body["failed_logins_window"].is_string(), "{body}");
}

#[tokio::test]
async fn patching_routes_validate_and_queue() {
    if skip_without_docker().await {
        return;
    }
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "local", "127.0.0.1", 22, &org).await;
    // A reboot needs confirm:true, and the local host is refused outright.
    let (status, body) =
        call_json(&state, "POST", "/servers/local/security/reboot", json!({"confirm": false}))
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call_json(&state, "POST", "/servers/local/security/reboot", json!({"confirm": true})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // A package name carrying shell syntax is refused before anything runs.
    let (status, body) = call_json(
        &state,
        "POST",
        "/servers/local/security/updates/package",
        json!({"package": "curl; rm -rf /"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A well-formed update is queued as a job (202 + job_id), and its log
    // route answers for that job.
    let (status, body) = call_json(
        &state,
        "POST",
        "/servers/local/security/updates/package",
        json!({"package": "curl"}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    assert!(!job_id.is_empty(), "{body}");
    let (status, body) =
        call(&state, "GET", &format!("/servers/local/security/jobs/{job_id}/logs")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["logs"].is_string(), "{body}");
    // Automatic updates: a bad time of day is refused; the read answers.
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/local/security/updates/automatic",
        json!({"enabled": true, "time": "25:99"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call(&state, "GET", "/servers/local/security/updates/automatic").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["supported"].is_boolean(), "{body}");
}

#[tokio::test]
async fn health_checks_record_unreachable_and_alert_once() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "srv-health-dead", "127.0.0.1", 1, &org).await;
    let (status, body) = call(&state, "GET", "/servers/srv-health-dead/health").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["unreachable_count"], json!(0), "{body}");
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-health-dead/health",
        json!({"unreachable_threshold": 2}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["unreachable_threshold"], json!(2), "{body}");
    // First failed check: counted, no alert yet.
    let (status, body) = call(&state, "POST", "/servers/srv-health-dead/health/check").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["health"]["unreachable_count"], json!(1), "{body}");
    assert!(
        matches!(body["reachability_alert_sent"], Value::Null | Value::Bool(false)),
        "no alert before the threshold: {body}"
    );
    // Second: the threshold is reached and the alert fires once.
    let (status, body) = call(&state, "POST", "/servers/srv-health-dead/health/check").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["health"]["unreachable_count"], json!(2), "{body}");
    assert_eq!(body["reachability_alert_sent"], json!("unreachable"), "{body}");
    // Third: still down, but no second alert for the same outage.
    let (status, body) = call(&state, "POST", "/servers/srv-health-dead/health/check").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        matches!(body["reachability_alert_sent"], Value::Null | Value::Bool(false)),
        "no second alert for the same outage: {body}"
    );
    assert_eq!(body["health"]["unreachable_alert_sent"], json!(true), "{body}");
    // No cleanup has run on this server.
    let (status, body) = call(&state, "GET", "/servers/srv-health-dead/cleanup-executions").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["executions"], json!([]), "{body}");
}

async fn ws_upgrade_status(state: &AppState, uri: &str) -> u16 {
    ws_upgrade_status_as(state, uri, AUTH_TOKEN).await
}

async fn ws_upgrade_status_as(state: &AppState, uri: &str, token: &str) -> u16 {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = routers::build_ws_router(state.clone()).with_state(state.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!(
        "GET {uri} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: __Host-oxploy_session={token}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 4096];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf)).await;
    server.abort();
    let n = read.map_or(0, |result| result.unwrap_or(0));
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    head.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0)
}
#[tokio::test]
async fn terminal_controls_refuse_upgrade_and_registries_attach() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "srv-term", "127.0.0.1", 22, &org).await;
    let (status, body) =
        call_json(&state, "PUT", "/servers/srv-term/security/terminal", json!({"enabled": false}))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], json!(false), "{body}");
    // A disabled terminal refuses the WebSocket upgrade itself.
    let status = ws_upgrade_status(&state, "/ws/terminal?server_id=srv-term").await;
    assert_eq!(status, 403, "a disabled terminal must refuse the upgrade");
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-term/security/terminal",
        json!({"enabled": true, "allowedIps": ["10.0.0.5", "192.168.0.0/16"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, "GET", "/servers/srv-term/security/terminal").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], json!(true), "{body}");
    assert_eq!(body["allowed_ips"], json!(["10.0.0.5", "192.168.0.0/16"]), "{body}");
    // The peer (127.0.0.1) is not on that allow-list: still refused.
    let status = ws_upgrade_status(&state, "/ws/terminal?server_id=srv-term").await;
    assert_eq!(status, 403, "an address off the allow-list must be refused");
    // With an empty allow-list every address may connect: the upgrade proceeds.
    let (status, body) =
        call_json(&state, "PUT", "/servers/srv-term/security/terminal", json!({"allowedIps": []}))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let status = ws_upgrade_status(&state, "/ws/terminal?server_id=srv-term").await;
    assert_eq!(status, 101, "an allowed upgrade must proceed");
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-term/security/terminal",
        json!({"allowedIps": ["not-an-ip"]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A registry attaches to the server; its password is never sent back.
    let (status, registry) = call_json(
        &state,
        "POST",
        "/registry",
        json!({
            "registry_name": "reg1",
            "username": "alice",
            "password": "pw-secret-value",
            "registry_url": "https://registry.example.com",
            "registry_type": "docker",
            "organization_id": org,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{registry}");
    assert!(
        !serde_json::to_string(&registry).unwrap().contains("pw-secret-value"),
        "the create answer must not carry the password: {registry}"
    );
    let registry_id = registry["id"].as_str().unwrap().to_owned();
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-term/registries",
        json!({"registry_ids": [registry_id]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert!(
        !serde_json::to_string(&body).unwrap().contains("pw-secret-value"),
        "the attach answer must not carry the password: {body}"
    );
    let (status, body) = call(&state, "GET", "/servers/srv-term/registries").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body[0]["id"], json!(registry_id), "{body}");
}

#[tokio::test]
async fn cloud_init_scripts_and_cloud_delete_guard() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    // An empty script and an oversized one are refused with a field error.
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-init-scripts",
        json!({"name": "empty", "script": "", "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let oversized = format!("#!{}", "x".repeat(40_000));
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-init-scripts",
        json!({"name": "big", "script": oversized, "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A script is stored and read back.
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-init-scripts",
        json!({"name": "init", "script": "#!/bin/sh\necho ok", "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["script"], json!("#!/bin/sh\necho ok"), "{body}");
    // An unknown provider name is refused before any call is made.
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/tokens",
        json!({"name": "t", "provider": "linode", "token": "x", "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Deleting a cloud-made server without saying whether to delete it at
    // the provider is refused; saying false keeps the provider server and
    // deletes only the row.
    insert_server(&state, "srv-cloud", "127.0.0.1", 22, &org).await;
    {
        use sea_orm::EntityTrait;
        let model = oxploy_infra::db::entities::server::Entity::find_by_id("srv-cloud".to_owned())
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        let mut active: oxploy_infra::db::entities::server::ActiveModel = model.into();
        active.cloud_provider = Set(Some("hetzner".to_owned()));
        active.cloud_provider_server_id = Set(Some("42".to_owned()));
        active.update(&state.db).await.unwrap();
    }
    let (status, body) = call(&state, "DELETE", "/servers/srv-cloud").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call_json(&state, "DELETE", "/servers/srv-cloud", json!({"delete_cloud_server": false}))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cloud_server_deleted"], json!(false), "{body}");
    let (status, _body) = call(&state, "GET", "/servers/srv-cloud").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn docker_tools_traversal_and_lookup() {
    if skip_without_docker().await {
        return;
    }
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    // A traversal path is refused before any container is started.
    let (status, body) = call_json(
        &state,
        "PUT",
        "/docker/volumes/testvol/file?path=/../../etc/passwd",
        json!({"content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // A well-formed path on a missing volume is a 404 from Docker itself.
    let (status, body) = call_json(
        &state,
        "PUT",
        "/docker/volumes/testvol/file?path=/ok.txt",
        json!({"content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // The by-name container lookup answers from the local daemon: nothing
    // matches a name that was never created.
    let (status, body) = call(
        &state,
        "GET",
        "/docker/containers/by-app-name?app_name=zzz-no-such-app-12345&server_id=local",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!([]), "{body}");
}

#[tokio::test]
async fn host_views_and_bulk_confirm() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "local", "127.0.0.1", 22, &org).await;
    // A destructive bulk action needs the server name typed as confirm.
    let (status, body) = call_json(
        &state,
        "POST",
        "/servers/local/containers/actions",
        json!({"action": "stop_all", "confirm": "wrong-name"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Pausing everything is refused on a Swarm target (the local default).
    let (status, body) = call_json(
        &state,
        "POST",
        "/servers/local/containers/actions",
        json!({"action": "pause_all", "confirm": "server local"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A journal unit off the allow-list (or none) is a 422 on unit.
    let (status, body) = call(&state, "GET", "/servers/local/logs?unit=auth").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call(&state, "GET", "/servers/local/logs").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // The process list reads the local host's /proc for real.
    let (status, body) = call(&state, "GET", "/servers/local/processes?limit=5").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let processes = body["processes"].as_array().unwrap();
    assert!(!processes.is_empty(), "{body}");
    assert!(processes.len() <= 5, "{body}");
    assert!(body["total"].as_u64().is_some(), "{body}");
}

#[tokio::test]
async fn terminal_sessions_local_and_validation() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let (status, body) = call(&state, "GET", "/terminals").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!([]), "{body}");
    // No server and no container named: refused on the target.
    let (status, body) = call_json(&state, "POST", "/terminals", json!({"name": "s1"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A bad session name and a zero size are field errors.
    let (status, body) =
        call_json(&state, "POST", "/terminals", json!({"name": "bad name!", "server_id": "local"}))
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals",
        json!({"name": "s1", "server_id": "local", "cols": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // A shell on the local host is not built from here: 501.
    let (status, body) =
        call_json(&state, "POST", "/terminals", json!({"name": "s1", "server_id": "local"})).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{body}");
    // The run-command API refuses the local host the same way, and an
    // empty command before that.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals/execute",
        json!({"server_id": "local", "command": "echo hi"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{body}");
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals/execute",
        json!({"server_id": "local", "command": "   "}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call_json(&state, "POST", "/terminals/execute", json!({"command": "echo hi"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call_json(&state, "DELETE", "/terminals/nope", json!({"confirm": true})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn swarm_and_image_routes_reach_the_daemon() {
    if skip_without_docker().await {
        return;
    }
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    // Buildx prune needs confirm:true, and a negative reservation is refused.
    let (status, body) = call_json(
        &state,
        "POST",
        "/docker/buildx/prune?server_id=local",
        json!({"confirm": false}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call_json(
        &state,
        "POST",
        "/docker/buildx/prune?server_id=local",
        json!({"confirm": true, "reserved_space_bytes": -5}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Image history for an image the daemon does not have is a 404 from it.
    let (status, body) = call(
        &state,
        "GET",
        "/docker/image-history?image_ref=zzz-nonexistent-image-98765&server_id=local",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // Listing Swarm secrets on a daemon that is no Swarm manager is an
    // error from the daemon itself, not a fabricated empty list.
    let (status, body) = call(&state, "GET", "/swarm/secrets?server_id=local").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
}

#[tokio::test]
async fn build_cache_of_the_named_server() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    // The local server's build cache, read from its daemon by name: where
    // the host's docker CLI has buildx it answers the daemon's records; a
    // CLI without it (the testbed's) is a server error, never fabricated
    // records.
    let (status, body) = call(&state, "GET", "/docker/build-cache?server_id=local").await;
    if status == StatusCode::OK {
        assert!(body.is_array(), "{body}");
    } else {
        assert!(status.is_server_error(), "{body}");
    }
    // A dead remote server is an error, never the panel host's records.
    insert_server(&state, "srv-cache-dead", "127.0.0.1", 1, &org).await;
    let (status, body) = call(&state, "GET", "/docker/build-cache?server_id=srv-cache-dead").await;
    assert_ne!(
        status,
        StatusCode::OK,
        "a dead remote must not answer with the local cache: {body}"
    );
    assert!(status.is_server_error(), "{body}");
}

// ---------------------------------------------------------------------------
// P11 follow-up (verify/p11b): Docker-backed proofs against a real daemon.
//
// Every container, volume and network here carries a unique `p11b-` name
// and is removed by a Drop guard, because the daemon is shared with the
// other tests of this binary. Nothing here initializes Swarm or touches a
// system service.
// ---------------------------------------------------------------------------

fn unique_docker_name(tag: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos =
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() % 1_000_000_000);
    format!("p11b-{tag}-{}-{nanos}", std::process::id())
}

/// Removes what it was given (containers, volumes, networks) when the test
/// ends, pass or panic.
struct DockerCleanup(Vec<Vec<String>>);

impl DockerCleanup {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn add(&mut self, args: &[&str]) {
        self.0.push(args.iter().map(|arg| arg.to_string()).collect());
    }
}

impl Drop for DockerCleanup {
    fn drop(&mut self) {
        for args in self.0.iter().rev() {
            let _ = std::process::Command::new("docker").args(args).output();
        }
    }
}

fn docker_cli(args: &[&str]) -> (bool, String) {
    match std::process::Command::new("docker").args(args).output() {
        Ok(output) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            (output.status.success(), text)
        }
        Err(error) => (false, error.to_string()),
    }
}

fn docker_cli_available() -> bool {
    docker_cli(&["version", "--format", "{{.Server.Version}}"]).0
}

/// `busybox:stable` is the helper image of the volume browser and the
/// smallest container these tests can run; where it cannot be pulled there
/// is nothing to prove against.
fn ensure_busybox() -> bool {
    if docker_cli(&["pull", "busybox:stable"]).0 {
        return true;
    }
    oxploy_test_support::containers::say(
        "SKIP: docker pull busybox:stable failed, so the Docker tests did not run",
    );
    false
}

fn run_sleep_container(clean: &mut DockerCleanup, name: &str, extra: &[&str]) -> String {
    clean.add(&["rm", "-f", name]);
    let mut args = vec!["run", "-d", "--name", name];
    args.extend(extra.iter().copied());
    args.push("busybox:stable");
    args.push("sleep");
    args.push("300");
    let (ok, output) = docker_cli(&args);
    assert!(ok, "docker run {name} failed: {output}");
    let (ok, id) = docker_cli(&["inspect", "-f", "{{.Id}}", name]);
    assert!(ok, "docker inspect {name} failed: {id}");
    id.trim().to_owned()
}

async fn send_raw(state: &AppState, method: &str, uri: &str, body: Vec<u8>) -> (StatusCode, Value) {
    let app = routers::build_api_v1(state).with_state(state.clone());
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(body))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

#[tokio::test]
async fn containers_findable_by_name_label_stack_and_service() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let svc = unique_docker_name("svc");
    let stack = unique_docker_name("stack");
    let one = unique_docker_name("one");
    let two = unique_docker_name("two");
    let id_one = run_sleep_container(
        &mut clean,
        &one,
        &[
            "--label",
            &format!("com.oxploy.app-name={svc}"),
            "--label",
            &format!("com.docker.compose.project={stack}"),
            "--label",
            "p11b.role=target",
        ],
    );
    let id_two = run_sleep_container(
        &mut clean,
        &two,
        &[
            "--label",
            &format!("com.oxploy.app-name={}", unique_docker_name("other")),
            "--label",
            "p11b.role=other",
        ],
    );
    let body_text = |body: &Value| body.to_string();

    let (status, body) = call(
        &state,
        "GET",
        &format!("/docker/containers/by-app-name?app_name={one}&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body_text(&body).contains(&id_one), "by-app-name must find {one}: {body}");
    assert!(!body_text(&body).contains(&id_two), "by-app-name must not find {two}: {body}");

    let (status, body) = call(
        &state,
        "GET",
        &format!(
            "/docker/containers/by-app-label?label_key=com.oxploy.app-name&label_value={svc}&server_id=local"
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body_text(&body).contains(&id_one), "by-app-label must find {one}: {body}");
    assert!(!body_text(&body).contains(&id_two), "by-app-label must not find {two}: {body}");

    let (status, body) = call(
        &state,
        "GET",
        "/docker/containers/by-app-label?label_key=p11b.role&label_value=target&server_id=local",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body_text(&body).contains(&id_one), "by-app-label must find {one}: {body}");
    assert!(!body_text(&body).contains(&id_two), "by-app-label must not find {two}: {body}");

    let (status, body) =
        call(&state, "GET", &format!("/docker/containers/stack/{stack}?server_id=local")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body_text(&body).contains(&id_one), "stack lookup must find {one}: {body}");
    assert!(!body_text(&body).contains(&id_two), "stack lookup must not find {two}: {body}");

    let (status, body) =
        call(&state, "GET", &format!("/docker/containers/service/{svc}?server_id=local")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body_text(&body).contains(&id_one), "service lookup must find {one}: {body}");
    assert!(!body_text(&body).contains(&id_two), "service lookup must not find {two}: {body}");

    let (status, body) = call(
        &state,
        "GET",
        &format!("/docker/containers/service/{}?server_id=local", unique_docker_name("nope")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!([]), "an unknown service answers an empty list: {body}");
}

#[tokio::test]
async fn volume_file_browser_round_trips_into_a_mounted_container() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let volume = unique_docker_name("vol");
    clean.add(&["volume", "rm", "-f", &volume]);
    let (ok, output) = docker_cli(&["volume", "create", &volume]);
    assert!(ok, "docker volume create failed: {output}");

    // Write through the browser, list it, read it back.
    let text = "hello from the p11b volume browser";
    let (status, body) = call_json(
        &state,
        "PUT",
        &format!("/docker/volumes/{volume}/file?path=/hello.txt&server_id=local"),
        json!({"content": text}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], json!(true), "{body}");

    let (status, body) =
        call(&state, "GET", &format!("/docker/volumes/{volume}/files?path=/&server_id=local"))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["name"].as_str())
            .any(|name| name == "hello.txt"),
        "the listing must show hello.txt: {body}"
    );

    let (status, body) = call(
        &state,
        "GET",
        &format!("/docker/volumes/{volume}/file?path=/hello.txt&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    {
        use base64::Engine as _;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(body["content"].as_str().unwrap())
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&decoded),
            text,
            "the read-back must be the written file"
        );
    }

    // The file is really in the volume: a container mounting it sees it.
    let (ok, output) = docker_cli(&[
        "run",
        "--rm",
        "-v",
        &format!("{volume}:/data"),
        "busybox:stable",
        "cat",
        "/data/hello.txt",
    ]);
    assert!(ok, "the mounting container could not read the file: {output}");
    assert_eq!(output.trim(), text, "the mounting container must see the written content");

    // A symlink out of the volume is refused with 400.
    let (ok, output) = docker_cli(&[
        "run",
        "--rm",
        "-v",
        &format!("{volume}:/data"),
        "busybox:stable",
        "ln",
        "-s",
        "/etc",
        "/data/esc",
    ]);
    assert!(ok, "making the symlink failed: {output}");
    let (status, body) = call(
        &state,
        "GET",
        &format!("/docker/volumes/{volume}/file?path=/esc/passwd&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a symlink out of the volume must be 400: {body}");
    // Reading a directory instead of a file is the helper's wrong-kind exit:
    // a field error, not a server error.
    let (status, body) =
        call(&state, "GET", &format!("/docker/volumes/{volume}/file?path=/&server_id=local")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "reading a directory must be 422: {body}");

    // Traversal and relative paths are refused.
    let (status, body) = call_json(
        &state,
        "PUT",
        &format!("/docker/volumes/{volume}/file?path=/../evil.txt&server_id=local"),
        json!({"content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call_json(
        &state,
        "PUT",
        &format!("/docker/volumes/{volume}/file?path=relative.txt&server_id=local"),
        json!({"content": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Delete needs confirm=true, and the root of the volume is refused.
    let (status, body) = call(
        &state,
        "DELETE",
        &format!("/docker/volumes/{volume}/file?path=/hello.txt&server_id=local"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "delete without confirm must be 422: {body}"
    );
    let (status, body) = call(
        &state,
        "DELETE",
        &format!("/docker/volumes/{volume}/file?path=/&confirm=true&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the volume root must be refused: {body}");
    let (status, body) = call(
        &state,
        "DELETE",
        &format!("/docker/volumes/{volume}/file?path=/hello.txt&confirm=true&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        &state,
        "GET",
        &format!("/docker/volumes/{volume}/file?path=/hello.txt&server_id=local"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the deleted file must be gone: {body}");
}

#[tokio::test]
async fn network_inspect_and_recreate_conflict_then_idle() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    let mut clean = DockerCleanup::new();
    let net_name = unique_docker_name("net");
    clean.add(&["network", "rm", &net_name]);

    let (status, body) = call_json(
        &state,
        "POST",
        "/networks",
        json!({"name": net_name, "organization_id": org, "server_id": "local", "driver": "bridge"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let network_id = body["network_id"].as_str().unwrap().to_owned();
    let docker_id = body["docker_id"].as_str().unwrap_or_default().to_owned();
    assert!(!docker_id.is_empty(), "the created network must have a Docker id: {body}");

    // Inspect: the network answers with its name and no containers.
    let (status, body) = call(&state, "GET", &format!("/networks/{network_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], json!(net_name), "{body}");
    assert_eq!(body["driver"], json!("bridge"), "{body}");
    assert_eq!(body["containers"], json!([]), "{body}");

    // Recreate without confirm is a field error.
    let (status, body) = call_json(
        &state,
        "POST",
        &format!("/networks/{network_id}/recreate"),
        json!({"confirm": false}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // With a container attached, recreate is 409 naming it, and the network
    // is left as it is.
    let holder = unique_docker_name("holder");
    let _holder_id = run_sleep_container(&mut clean, &holder, &["--network", &net_name]);
    let (status, body) = call_json(
        &state,
        "POST",
        &format!("/networks/{network_id}/recreate"),
        json!({"confirm": true}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let detail = body["detail"].as_str().unwrap_or_default();
    assert!(detail.contains(&holder), "the 409 must name the container on the network: {detail}");
    let (status, body) = call(&state, "GET", &format!("/networks/{network_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.to_string().contains(&holder),
        "the network must still hold the container: {body}"
    );

    // Idle, recreate removes and makes it again from its row.
    let (ok, output) = docker_cli(&["rm", "-f", &holder]);
    assert!(ok, "stopping the holder failed: {output}");
    let (status, body) = call_json(
        &state,
        "POST",
        &format!("/networks/{network_id}/recreate"),
        json!({"confirm": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], json!(true), "{body}");
    assert_eq!(body["removed_first"], json!(true), "{body}");
    let new_docker_id = body["docker_id"].as_str().unwrap_or_default();
    assert!(!new_docker_id.is_empty(), "{body}");
    let (status, body) = call(&state, "GET", &format!("/networks/{network_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["id"],
        json!(new_docker_id),
        "inspect must answer the recreated network: {body}"
    );
    assert_eq!(body["containers"], json!([]), "{body}");

    // Removing through the API takes the Docker network away too.
    let (status, body) = call(&state, "DELETE", &format!("/networks/{network_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (ok, _) = docker_cli(&["network", "inspect", &net_name]);
    assert!(!ok, "the Docker network must be gone after the API delete");
}

#[tokio::test]
async fn cluster_upload_writes_the_file_inside_the_container() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let holder = unique_docker_name("up");
    let holder_id = run_sleep_container(&mut clean, &holder, &[]);

    let content = b"cluster-upload-content-p11b".to_vec();
    let (status, body) = send_raw(
        &state,
        "POST",
        &format!(
            "/docker/containers/{holder_id}/upload?path=/tmp&filename=hello.txt&server_id=local"
        ),
        content.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], json!(true), "{body}");

    let (ok, output) = docker_cli(&["exec", &holder, "cat", "/tmp/hello.txt"]);
    assert!(ok, "reading the uploaded file failed: {output}");
    assert_eq!(output.trim(), String::from_utf8_lossy(&content).trim().to_owned());

    // A filename carrying directories is reduced to its base name inside the
    // destination, never written outside it.
    let (status, body) = send_raw(
        &state,
        "POST",
        &format!(
            "/docker/containers/{holder_id}/upload?path=/tmp&filename=../evil.txt&server_id=local"
        ),
        b"evil".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (ok, output) = docker_cli(&["exec", &holder, "test", "-f", "/tmp/evil.txt"]);
    assert!(ok, "the sanitized filename must land in /tmp: {output}");
    let (ok, _) = docker_cli(&["exec", &holder, "test", "-f", "/evil.txt"]);
    assert!(!ok, "nothing may be written outside the destination directory");

    // A destination with traversal is refused with 400.
    let (status, body) = send_raw(
        &state,
        "POST",
        &format!(
            "/docker/containers/{holder_id}/upload?path=/tmp/../etc&filename=x.txt&server_id=local"
        ),
        b"x".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn image_history_of_a_real_image_and_a_buildx_prune() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !docker_cli_available() {
        return;
    }
    if !docker_cli(&["buildx", "version"]).0 {
        oxploy_test_support::containers::say(
            "SKIP: this Docker CLI has no buildx, so the prune did not run",
        );
        return;
    }
    if !docker_cli(&["pull", "busybox:stable"]).0 {
        oxploy_test_support::containers::say(
            "SKIP: docker pull busybox:stable failed, so image history did not run",
        );
        return;
    }
    let state = state().await;

    let (status, body) =
        call(&state, "GET", "/docker/image-history?image_ref=busybox:stable&server_id=local").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let history = body.as_array().unwrap();
    assert!(!history.is_empty(), "a real image must answer its layers: {body}");
    for layer in history {
        assert!(layer["created_by"].is_string(), "each layer names its command: {layer}");
        assert!(layer["size"].is_number(), "each layer carries its size: {layer}");
    }
    assert!(
        history.iter().any(|layer| layer["tags"].to_string().contains("busybox:stable")),
        "the newest layer must carry the image tag: {body}"
    );

    // The prune refuses without confirm, then reclaims for real.
    let (status, body) = call_json(
        &state,
        "POST",
        "/docker/buildx/prune?server_id=local",
        json!({"confirm": false}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) =
        call_json(&state, "POST", "/docker/buildx/prune?server_id=local", json!({"confirm": true}))
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], json!(true), "{body}");
    assert!(body["space_reclaimed_bytes"].is_number(), "{body}");
    assert!(body["caches_deleted"].is_array(), "{body}");

    // Pruning the build cache leaves images in place.
    let (status, body) =
        call(&state, "GET", "/docker/image-history?image_ref=busybox:stable&server_id=local").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.as_array().unwrap().is_empty(), "{body}");
}

#[tokio::test]
async fn exposed_ports_shows_a_published_container_port() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "local", "127.0.0.1", 22, &org).await;
    // A host port nobody in this test took yet.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host_port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut clean = DockerCleanup::new();
    let holder = unique_docker_name("ports");
    let _ = run_sleep_container(&mut clean, &holder, &["-p", &format!("{host_port}:80")]);

    let (status, body) = call(&state, "GET", "/servers/local/security/exposed-ports").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ports = body["ports"].as_array().unwrap();
    let found = ports.iter().find(|port| port["port"] == json!(host_port));
    let found =
        found.unwrap_or_else(|| panic!("the published port {host_port} must be listed: {body}"));
    assert!(
        found["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .any(|address| address == "0.0.0.0"),
        "the published port listens for the network: {found}"
    );
    assert_eq!(found["docker_name"], json!(holder), "the container must be named: {found}");
}

#[tokio::test]
async fn process_list_fields_ordering_and_cap() {
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "local", "127.0.0.1", 22, &org).await;
    let (status, body) = call(&state, "GET", "/servers/local/processes?limit=5").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let processes = body["processes"].as_array().unwrap();
    assert!(!processes.is_empty() && processes.len() <= 5, "{body}");
    let total = body["total"].as_u64().unwrap();
    assert!(total >= processes.len() as u64, "{body}");
    let mut previous_cpu = f64::INFINITY;
    for process in processes {
        assert!(process["pid"].as_u64().is_some_and(|pid| pid > 0), "{process}");
        assert!(process["parent"].is_number(), "{process}");
        assert!(!process["user"].as_str().unwrap_or_default().is_empty(), "{process}");
        assert!(!process["state"].as_str().unwrap_or_default().is_empty(), "{process}");
        assert!(!process["name"].as_str().unwrap_or_default().is_empty(), "{process}");
        assert!(process["command"].is_string(), "{process}");
        let cpu = process["cpu_percent"].as_f64().unwrap();
        assert!(cpu >= 0.0, "{process}");
        assert!(cpu <= previous_cpu, "processes are ordered by CPU use, busiest first: {body}");
        previous_cpu = cpu;
        assert!(process["memory_bytes"].is_number(), "{process}");
        assert!(process["threads"].as_u64().is_some_and(|threads| threads >= 1), "{process}");
        assert!(process["cpu_seconds"].is_number(), "{process}");
    }
    // The cap: asking for more than the maximum answers at most the maximum.
    let (status, body) = call(&state, "GET", "/servers/local/processes?limit=5000").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["processes"].as_array().unwrap().len() <= 1000, "{body}");
}

// ---------------------------------------------------------------------------
// CLD-001, CLD-006, CLD-007 through the API against a fake Hetzner stand-in.
// ---------------------------------------------------------------------------

struct FakeRoute {
    method: &'static str,
    path: &'static str,
    status: u16,
    body: Value,
}

/// The path a provider asked for, with percent escapes read back: an id
/// with a hyphen travels as `inst%2D1`, and the route table names it plain.
fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or_default();
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A stand-in for a cloud API on a loopback port. Answers from the route
/// table and records every request as `METHOD path body`. The control path
/// `/__set_off` replaces the body of the GET route `off_path` with `off_body`,
/// so a test child can make the provider report its server off.
fn start_fake_cloud(routes: Vec<FakeRoute>, off_path: &'static str, off_body: Value) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let routes = std::sync::Arc::new(std::sync::Mutex::new(routes));
    let off_body = std::sync::Arc::new(off_body);
    let seen_thread = std::sync::Arc::clone(&seen);
    let routes_thread = std::sync::Arc::clone(&routes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let routes = std::sync::Arc::clone(&routes_thread);
            let seen = std::sync::Arc::clone(&seen_thread);
            let off_body = std::sync::Arc::clone(&off_body);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    return;
                }
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            if line == "\r\n" || line == "\n" {
                                break;
                            }
                            if let Some(value) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                content_length = value.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                }
                let mut bytes = vec![0u8; content_length];
                let _ = reader.read_exact(&mut bytes);
                let parts: Vec<&str> = request_line.split_whitespace().collect();
                let (method, path) =
                    (parts.first().copied().unwrap_or(""), parts.get(1).copied().unwrap_or(""));
                let body_text = String::from_utf8_lossy(&bytes).into_owned();
                let bare_path = percent_decode(path.split('?').next().unwrap_or(path));
                // Control paths for the cloud test, which runs in a child
                // process: they are not provider calls and are not recorded.
                let (status_code, payload) = if bare_path == "/__seen" {
                    (200, seen.lock().unwrap().join("\n"))
                } else if bare_path == "/__set_off" {
                    {
                        let mut table = routes.lock().unwrap();
                        for route in table.iter_mut() {
                            if route.method == "GET" && route.path == off_path {
                                route.body = (*off_body).clone();
                            }
                        }
                    }
                    (200, "ok".to_string())
                } else {
                    seen.lock().unwrap().push(format!("{method} {path} {body_text}"));
                    let (status_code, answer) = {
                        let table = routes.lock().unwrap();
                        table
                            .iter()
                            .find(|r| r.method == method && r.path == bare_path)
                            .map_or_else(
                                || (
                                    404,
                                    json!({"error": {"code": "not_found", "message": "no such route"}}),
                                ),
                                |route| (route.status, route.body.clone()),
                            )
                    };
                    let payload =
                        if status_code == 204 { String::new() } else { answer.to_string() };
                    (status_code, payload)
                };
                let reason = match status_code {
                    200 => "OK",
                    201 => "Created",
                    202 => "Accepted",
                    204 => "No Content",
                    _ => "Not Found",
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status_code} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.flush();
            });
        }
    });
    base
}

#[tokio::test]
async fn cloud_api_against_a_fake_hetzner_full_create_segment_and_status_sync() {
    if skip_without_database().await {
        return;
    }
    let server_json = json!({
        "id": 42, "name": "p11b-cloud-vm", "status": "running",
        "public_net": {"ipv4": {"ip": "127.0.0.1"}},
        "datacenter": {"location": {"name": "fsn1"}},
        "server_type": {"name": "cx22"}, "image": {"name": "ubuntu-24.04"},
        "created": "2026-01-01T00:00:00+00:00"
    });
    let mut off_server = server_json.clone();
    off_server["status"] = json!("off");
    let base = start_fake_cloud(
        vec![
            FakeRoute {
                method: "GET",
                path: "/locations",
                status: 200,
                body: json!({"locations": [{"name": "fsn1", "city": "Falkenstein", "country": "DE"}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/server_types",
                status: 200,
                body: json!({"server_types": [{"name": "cx22", "cores": 2, "memory": 4, "disk": 40, "architecture": {"x86": true}, "locations": [{"location": "fsn1", "available": true, "deprecation": null}]}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/images",
                status: 200,
                body: json!({"images": [{"name": "ubuntu-24.04", "os_flavor": "ubuntu", "os_version": "24.04"}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/ssh_keys",
                status: 200,
                body: json!({"ssh_keys": [{"id": 7, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3test"}]}),
            },
            FakeRoute {
                method: "POST",
                path: "/ssh_keys",
                status: 201,
                body: json!({"ssh_key": {"id": 7, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3test"}}),
            },
            FakeRoute {
                method: "POST",
                path: "/servers",
                status: 201,
                body: json!({"server": server_json.clone()}),
            },
            FakeRoute {
                method: "GET",
                path: "/servers/42",
                status: 200,
                body: json!({"server": server_json.clone()}),
            },
            FakeRoute { method: "DELETE", path: "/servers/42", status: 204, body: json!(null) },
            FakeRoute {
                method: "GET",
                path: "/servers",
                status: 200,
                body: json!({"servers": [server_json.clone()]}),
            },
        ],
        "/servers/42",
        json!({"server": off_server}),
    );
    // The provider client reads its base from the environment when it is
    // made, per request. Mutating this process's environment is unsafe in
    // edition 2024 and denied crate-wide, so the test runs itself in a
    // child process with the variable already set for it; the stand-in
    // keeps serving while the child runs, and the child asks it what it
    // recorded, and changes its mind, through the control paths above.
    if std::env::var("P11B_CLOUD_CHILD").as_deref() == Ok("1") {
        let base = std::env::var("OXPLOY_HETZNER_API_BASE")
            .unwrap_or_else(|_| panic!("the child must be given the stand-in base"));
        Box::pin(cloud_api_fake_hetzner_body(&base)).await;
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .args([
            "cloud_api_against_a_fake_hetzner_full_create_segment_and_status_sync",
            "--exact",
            "--nocapture",
        ])
        .env("P11B_CLOUD_CHILD", "1")
        .env("OXPLOY_HETZNER_API_BASE", &base)
        // The test-only data key: the parent hands it to the child in its
        // environment, and the child puts its AppState on the same key (see
        // cloud_api_fake_hetzner_body), which is what the job half reads.
        .env("OXPLOY_DATA_KEY", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "the cloud child process failed:\n{stdout}\n{stderr}");
}

/// One plain HTTP GET against the stand-in, answered with its body.
async fn raw_http_get(base: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let authority = base.strip_prefix("http://").unwrap_or(base);
    let mut stream = tokio::net::TcpStream::connect(authority).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    text.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned()
}

/// What the stand-in recorded, asked over its control path.
async fn fake_seen(base: &str) -> String {
    raw_http_get(base, "/__seen").await
}

async fn cloud_api_fake_hetzner_body(base: &str) {
    let mut state = state().await;
    // The job half of this flow decrypts stored secrets with the key in
    // the environment of its process (oxploy_jobs::secrets), while a test
    // AppState carries a generated key of its own. The parent process set
    // OXPLOY_DATA_KEY for this child, so the state encrypts with it too.
    {
        let hex = std::env::var("OXPLOY_DATA_KEY").unwrap();
        let key = oxploy_auth::parse_key(&hex).unwrap();
        state.encryption_key = Some(std::sync::Arc::new(key));
    }
    let org = new_organization(&state).await;

    // CLD-001: a token is validated against its provider before it is
    // stored, stored encrypted, and never sent back.
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/tokens",
        json!({"name": "fake-hetzner", "provider": "hetzner", "token": "fake-token-123", "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("fake-token-123"), "the token must not come back: {body}");
    let token_id = body["id"].as_str().unwrap().to_owned();
    {
        use sea_orm::EntityTrait;
        let row =
            oxploy_infra::db::entities::cloud_provider_token::Entity::find_by_id(token_id.clone())
                .one(&state.db)
                .await
                .unwrap()
                .unwrap();
        assert!(row.token.starts_with("enc:"), "the token is stored encrypted: {}", row.token);
        assert!(!row.token.contains("fake-token-123"), "the plaintext must not be stored");
    }
    let (status, body) =
        call(&state, "POST", &format!("/cloud-providers/tokens/{token_id}/validate")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (uri, needle) in [
        (format!("/cloud-providers/tokens/{token_id}/regions"), "fsn1"),
        (format!("/cloud-providers/tokens/{token_id}/sizes?region=fsn1"), "cx22"),
        (format!("/cloud-providers/tokens/{token_id}/images"), "ubuntu-24.04"),
        (format!("/cloud-providers/tokens/{token_id}/ssh-keys"), "oxploy"),
    ] {
        let (status, body) = call(&state, "GET", &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.to_string().contains(needle), "{uri} must answer from the stand-in: {body}");
    }

    // CLD-006: the script is stored encrypted; its text is read back over
    // the API by the owner alone (the existing test) and here only its at
    // rest form is checked.
    // No trailing newline: the stored script is kept trimmed, and the
    // user_data assertion below compares it byte for byte.
    let script_text = "#!/bin/sh\necho SECRET-MARKER-p11b";
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-init-scripts",
        json!({"name": "p11b-init", "script": script_text, "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let script_id = body["id"].as_str().unwrap().to_owned();
    {
        use sea_orm::EntityTrait;
        let row =
            oxploy_infra::db::entities::cloud_init_script::Entity::find_by_id(script_id.clone())
                .one(&state.db)
                .await
                .unwrap()
                .unwrap();
        assert!(row.script.starts_with("enc:"), "the script is stored encrypted");
        assert!(!row.script.contains("SECRET-MARKER-p11b"), "the plaintext must not be at rest");
    }

    // The SSH key of Oxploy the job will upload its public half of.
    {
        use sea_orm::ActiveModelTrait;
        let now = chrono::Utc::now().naive_utc().to_string();
        oxploy_infra::db::entities::ssh_key::ActiveModel {
            ssh_key_id: Set("p11b-cloud-key".to_string()),
            private_key: Set("p11b-fake-private-key".to_string()),
            public_key: Set("ssh-ed25519 AAAAC3FakeP11b".to_string()),
            name: Set("p11b-cloud-key".to_string()),
            description: Set(None),
            created_at: Set(now),
            last_used_at: Set(None),
            organization_id: Set(org.clone()),
        }
        .insert(&state.db)
        .await
        .unwrap();
    }

    // CLD-002 (create segment): the API asks the provider that the order
    // can be placed, writes the server row and queues the job.
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11b-cloud-vm",
            "token_id": token_id,
            "region": "fsn1",
            "size": "cx22",
            "image": "ubuntu-24.04",
            "ssh_key_id": "p11b-cloud-key",
            "cloud_init_script_id": script_id,
            "organization_id": org,
            "port": 29998,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let server_id = body["server"]["server_id"]
        .as_str()
        .or_else(|| body["server"]["id"].as_str())
        .unwrap_or_else(|| panic!("the 202 answer must carry the server: {body}"))
        .to_owned();

    // Run the queued job itself until it waits for SSH on the fake address:
    // that proves the key upload, the create carrying the script as
    // `user_data`, and the row keeping the provider's id and address. SSH
    // to a stand-in cannot answer, so the run is stopped there by timeout;
    // the remaining provisioning of a real machine is not claimed.
    // The job writes its log and known_hosts under its data directory; the
    // test state's points at /var/lib/oxploy, which this machine may not
    // write, so the run gets a temporary one of its own.
    let data_dir = std::env::temp_dir()
        .join(format!("p11b-cloud-{}-{}", std::process::id(), unique_docker_name("dir")))
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(&data_dir).unwrap();
    let job = oxploy_jobs::cloud_provision::CloudProvisionJob {
        server_id: server_id.clone(),
        data_dir: data_dir.clone(),
    };
    let stopped = tokio::time::timeout(
        std::time::Duration::from_secs(45),
        oxploy_jobs::cloud_provision::run(&state.db, &job_id, &job),
    )
    .await;
    assert!(stopped.is_err(), "the job must be waiting on SSH to the fake address: {stopped:?}");
    {
        use sea_orm::EntityTrait;
        let row = oxploy_infra::db::entities::server::Entity::find_by_id(server_id.clone())
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.cloud_provider_server_id.as_deref(), Some("42"), "the provider id is kept");
        assert_eq!(row.ip_address, "127.0.0.1", "the provider address is kept");
        assert_eq!(
            row.cloud_provision_status.as_deref(),
            Some("provisioning"),
            "the interrupted run leaves the row where it stopped"
        );
    }
    {
        use base64::Engine as _;
        let logged = fake_seen(base).await;
        assert!(logged.contains("POST /ssh_keys"), "the key upload happened: {logged}");
        assert!(logged.contains("POST /servers "), "the create happened: {logged}");
        let create_body = logged
            .lines()
            .find(|line| line.starts_with("POST /servers "))
            .unwrap_or_else(|| panic!("the create request was recorded: {logged}"));
        let encoded = create_body
            .split("\"user_data\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or_else(|| panic!("the create carried user_data: {create_body}"));
        let decoded = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&decoded),
            script_text,
            "the cloud-init script is sent as the user_data of the server"
        );
    }
    // No log holds the script: the log file the run wrote tells the create
    // and never the script. (The logs route reads the same file from the
    // configured data directory, which is /var/lib/oxploy in a test state.)
    let log_path = oxploy_jobs::server_patching::JobLog::new(&data_dir, Some(&server_id), &job_id)
        .unwrap()
        .path()
        .to_owned();
    let logs = std::fs::read_to_string(&log_path).unwrap();
    assert!(!logs.contains("SECRET-MARKER-p11b"), "no log holds the script: {logs}");
    assert!(logs.contains("Creating the server"), "the log tells the create: {logs}");
    let _ = std::fs::remove_dir_all(&data_dir);

    // CLD-007 status sync: when the stand-in starts saying the server is
    // off, the two-minute pass keeps that on the row, and GET answers it.
    assert_eq!(raw_http_get(base, "/__set_off").await, "ok");
    Box::pin(oxploy_jobs::cloud_provision::status_pass(&state.db)).await;
    {
        use sea_orm::EntityTrait;
        let row = oxploy_infra::db::entities::server::Entity::find_by_id(server_id.clone())
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.cloud_status.as_deref(),
            Some("off"),
            "status_pass keeps what the provider says"
        );
        assert!(row.cloud_status_checked_at.is_some(), "the check time is kept");
    }
    let (status, body) = call(&state, "GET", &format!("/servers/{server_id}/cloud")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("off"), "{body}");
    assert_eq!(body["provider_server_id"], json!("42"), "{body}");
    assert_eq!(body["provision_status"], json!("provisioning"), "{body}");

    // The run above was the job itself, taken straight off the queue; its
    // row still says queued, which the delete guard reads as a job still
    // making the server ready. Move it through the queue's own transitions
    // as a worker would: claimed, then done.
    {
        use oxploy_infra::db::entities::enums::JobStatus;
        use oxploy_jobs::queue::{Holder, transition};
        transition(
            &state.db,
            &job_id,
            JobStatus::Queued,
            JobStatus::Running,
            Holder::Worker("p11b-test-worker"),
            None,
        )
        .await
        .unwrap();
        transition(
            &state.db,
            &job_id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker("p11b-test-worker"),
            None,
        )
        .await
        .unwrap();
    }

    // CLD-007 delete: without the field, refused and nothing is deleted at
    // the provider; with it, the stand-in receives the delete.
    let (status, body) = call(&state, "DELETE", &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let seen_before = fake_seen(base).await;
    assert!(
        !seen_before.lines().any(|line| line.starts_with("DELETE /servers/42")),
        "the provider must not be asked to delete without the field"
    );
    let (status, body) = call_json(
        &state,
        "DELETE",
        &format!("/servers/{server_id}"),
        json!({"delete_cloud_server": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cloud_server_deleted"], json!(true), "{body}");
    let seen_after = fake_seen(base).await;
    assert!(
        seen_after.lines().any(|line| line.starts_with("DELETE /servers/42")),
        "the delete must reach the provider: {seen_after}"
    );
    let (status, _body) = call(&state, "GET", &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// CLD-003, CLD-004, CLD-005 through the API against fake Vultr,
// DigitalOcean and Hostinger stand-ins.
// ---------------------------------------------------------------------------

const P11C_DATA_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn spawn_cloud_child(test_name: &str, marker: &str, env_name: &str, base: &str) {
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .args([test_name, "--exact", "--nocapture"])
        .env("P11C_CLOUD_CHILD", marker)
        .env(env_name, base)
        .env("OXPLOY_DATA_KEY", P11C_DATA_KEY)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "the cloud child process failed:\n{stdout}\n{stderr}");
}

async fn cloud_child_state() -> (AppState, String) {
    let mut state = state().await;
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap();
    let key = oxploy_auth::parse_key(&hex).unwrap();
    state.encryption_key = Some(std::sync::Arc::new(key));
    let org = new_organization(&state).await;
    (state, org)
}

async fn store_cloud_token(state: &AppState, org: &str, provider: &str, name: &str) -> String {
    use sea_orm::EntityTrait;
    let token = "fake-token-123";
    let (status, body) = call_json(
        state,
        "POST",
        "/cloud-providers/tokens",
        json!({"name": name, "provider": provider, "token": token, "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(token), "the token must not come back: {body}");
    let token_id = body["id"].as_str().unwrap().to_owned();
    let row =
        oxploy_infra::db::entities::cloud_provider_token::Entity::find_by_id(token_id.clone())
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
    assert!(row.token.starts_with("enc:"), "the token is stored encrypted: {}", row.token);
    assert!(!row.token.contains(token), "the plaintext must not be stored");
    let (status, body) =
        call(state, "POST", &format!("/cloud-providers/tokens/{token_id}/validate")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    token_id
}

async fn create_cloud_script(state: &AppState, org: &str, name: &str, script_text: &str) -> String {
    use sea_orm::EntityTrait;
    let (status, body) = call_json(
        state,
        "POST",
        "/cloud-init-scripts",
        json!({"name": name, "script": script_text, "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let script_id = body["id"].as_str().unwrap().to_owned();
    let row = oxploy_infra::db::entities::cloud_init_script::Entity::find_by_id(script_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert!(row.script.starts_with("enc:"), "the script is stored encrypted");
    assert!(!row.script.contains(script_text), "the plaintext must not be at rest");
    script_id
}

async fn insert_cloud_ssh_key(state: &AppState, org: &str) {
    use sea_orm::ActiveModelTrait;
    let now = chrono::Utc::now().naive_utc().to_string();
    oxploy_infra::db::entities::ssh_key::ActiveModel {
        ssh_key_id: Set("p11c-cloud-key".to_string()),
        private_key: Set("p11c-fake-private-key".to_string()),
        public_key: Set("ssh-ed25519 AAAAC3FakeP11c".to_string()),
        name: Set("p11c-cloud-key".to_string()),
        description: Set(None),
        created_at: Set(now),
        last_used_at: Set(None),
        organization_id: Set(org.to_string()),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

fn recorded_body(logged: &str, prefix: &str) -> Value {
    let line = logged
        .lines()
        .find(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} was recorded: {logged}"));
    let body = line.strip_prefix(prefix).unwrap_or_default();
    serde_json::from_str(body)
        .unwrap_or_else(|error| panic!("{prefix:?} body is not JSON ({error}): {body}"))
}

async fn run_provision_job_to_ssh_wait(
    state: &AppState,
    server_id: &str,
    job_id: &str,
    cloud_id: &str,
    ip_address: &str,
    script_marker: &str,
) {
    use sea_orm::EntityTrait;
    let data_dir = std::env::temp_dir()
        .join(format!("p11c-cloud-{}-{}", std::process::id(), unique_docker_name("dir")))
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(&data_dir).unwrap();
    let job = oxploy_jobs::cloud_provision::CloudProvisionJob {
        server_id: server_id.to_owned(),
        data_dir: data_dir.clone(),
    };
    let stopped = tokio::time::timeout(
        std::time::Duration::from_secs(45),
        oxploy_jobs::cloud_provision::run(&state.db, job_id, &job),
    )
    .await;
    assert!(stopped.is_err(), "the job must be waiting on SSH to the fake address: {stopped:?}");
    let row = oxploy_infra::db::entities::server::Entity::find_by_id(server_id.to_owned())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.cloud_provider_server_id.as_deref(), Some(cloud_id));
    assert_eq!(row.ip_address, ip_address);
    assert_eq!(row.cloud_provision_status.as_deref(), Some("provisioning"));
    let log_path = oxploy_jobs::server_patching::JobLog::new(&data_dir, Some(server_id), job_id)
        .unwrap()
        .path()
        .to_owned();
    let logs = std::fs::read_to_string(&log_path).unwrap();
    assert!(!logs.contains(script_marker), "no log holds the script: {logs}");
    assert!(logs.contains("Creating the server"), "the log tells the create: {logs}");
    let _ = std::fs::remove_dir_all(&data_dir);
}

async fn assert_cloud_status_off(state: &AppState, server_id: &str, cloud_id: &str) {
    use sea_orm::EntityTrait;
    Box::pin(oxploy_jobs::cloud_provision::status_pass(&state.db)).await;
    let row = oxploy_infra::db::entities::server::Entity::find_by_id(server_id.to_owned())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.cloud_status.as_deref(), Some("off"), "status_pass keeps the provider status");
    assert!(row.cloud_status_checked_at.is_some(), "the check time is kept");
    let (status, body) = call(state, "GET", &format!("/servers/{server_id}/cloud")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("off"), "{body}");
    assert_eq!(body["provider_server_id"], json!(cloud_id), "{body}");
    assert_eq!(body["provision_status"], json!("provisioning"), "{body}");
}

async fn close_job_and_delete_cloud(
    state: &AppState,
    server_id: &str,
    job_id: &str,
    base: &str,
    delete_marker: &str,
) -> Value {
    {
        use oxploy_infra::db::entities::enums::JobStatus;
        use oxploy_jobs::queue::{Holder, transition};
        transition(
            &state.db,
            job_id,
            JobStatus::Queued,
            JobStatus::Running,
            Holder::Worker("p11c-test-worker"),
            None,
        )
        .await
        .unwrap();
        transition(
            &state.db,
            job_id,
            JobStatus::Running,
            JobStatus::Done,
            Holder::Worker("p11c-test-worker"),
            None,
        )
        .await
        .unwrap();
    }
    let (status, body) = call(state, "DELETE", &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let seen_before = fake_seen(base).await;
    assert!(
        !seen_before.lines().any(|line| line.starts_with(delete_marker)),
        "the provider must not be asked to delete without the field: {seen_before}"
    );
    let (status, body) = call_json(
        state,
        "DELETE",
        &format!("/servers/{server_id}"),
        json!({"delete_cloud_server": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cloud_server_deleted"], json!(true), "{body}");
    let seen_after = fake_seen(base).await;
    assert!(
        seen_after.lines().any(|line| line.starts_with(delete_marker)),
        "the delete must reach the provider: {seen_after}"
    );
    let (status, _body) = call(state, "GET", &format!("/servers/{server_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    body
}

#[tokio::test]
async fn cloud_api_against_a_fake_vultr_full_create_segment_and_status_sync() {
    if skip_without_database().await {
        return;
    }
    let instance = json!({
        "id": "inst-1", "label": "p11c-vultr-vm", "main_ip": "127.0.0.1",
        "region": "ewr", "plan": "vhf-1c-1gb", "os_id": 2287,
        "status": "active", "server_status": "ok", "power_status": "running",
        "date_created": "2026-01-01T00:00:00+00:00",
        "tags": ["oxploy-server-id:srv"]
    });
    let mut off_instance = instance.clone();
    off_instance["power_status"] = json!("stopped");
    let base = start_fake_cloud(
        vec![
            FakeRoute {
                method: "GET",
                path: "/account",
                status: 200,
                body: json!({"account": {"email": "a@b.c"}}),
            },
            FakeRoute {
                method: "GET",
                path: "/regions",
                status: 200,
                body: json!({"regions": [{"id": "ewr", "city": "New Jersey", "country": "US"}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/plans",
                status: 200,
                body: json!({"plans": [{"id": "vhf-1c-1gb", "cpu": 1, "ram": 1024, "disk": 25, "locations": ["ewr"]}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/os",
                status: 200,
                body: json!({"os": [{"id": 2287, "name": "Ubuntu 24.04 LTS", "family": "ubuntu", "arch": "x64", "windows": false}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/ssh-keys",
                status: 200,
                body: json!({"ssh_keys": [{"id": "key-old", "name": "existing", "ssh_key": "ssh-ed25519 AAAAC3existing"}]}),
            },
            FakeRoute {
                method: "POST",
                path: "/ssh-keys",
                status: 201,
                body: json!({"ssh_key": {"id": "key-1", "name": "oxploy", "ssh_key": "ssh-ed25519 AAAAC3FakeP11c"}}),
            },
            FakeRoute {
                method: "POST",
                path: "/instances",
                status: 202,
                body: json!({"instance": instance.clone()}),
            },
            FakeRoute {
                method: "GET",
                path: "/instances/inst-1",
                status: 200,
                body: json!({"instance": instance.clone()}),
            },
            FakeRoute {
                method: "DELETE",
                path: "/instances/inst-1",
                status: 204,
                body: json!(null),
            },
            FakeRoute {
                method: "GET",
                path: "/instances",
                status: 200,
                body: json!({"instances": [instance.clone()]}),
            },
        ],
        "/instances/inst-1",
        json!({"instance": off_instance}),
    );
    if std::env::var("P11C_CLOUD_CHILD").as_deref() == Ok("vultr") {
        let base = std::env::var("OXPLOY_VULTR_API_BASE")
            .unwrap_or_else(|_| panic!("the child must be given the stand-in base"));
        Box::pin(cloud_api_fake_vultr_body(&base)).await;
        return;
    }
    spawn_cloud_child(
        "cloud_api_against_a_fake_vultr_full_create_segment_and_status_sync",
        "vultr",
        "OXPLOY_VULTR_API_BASE",
        &base,
    );
}

async fn cloud_api_fake_vultr_body(base: &str) {
    let (state, org) = cloud_child_state().await;
    let token_id = store_cloud_token(&state, &org, "vultr", "fake-vultr").await;
    for (uri, needle) in [
        (format!("/cloud-providers/tokens/{token_id}/regions"), "ewr"),
        (format!("/cloud-providers/tokens/{token_id}/sizes?region=ewr"), "vhf-1c-1gb"),
        (format!("/cloud-providers/tokens/{token_id}/images"), "2287"),
        (format!("/cloud-providers/tokens/{token_id}/ssh-keys"), "key-old"),
    ] {
        let (status, body) = call(&state, "GET", &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.to_string().contains(needle), "{uri} must answer from the stand-in: {body}");
    }
    let script_text = "#!/bin/sh\necho SECRET-MARKER-p11c-vultr";
    let script_id = create_cloud_script(&state, &org, "p11c-vultr-init", script_text).await;
    insert_cloud_ssh_key(&state, &org).await;
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11c-vultr-vm",
            "token_id": token_id,
            "region": "ewr",
            "size": "vhf-1c-1gb",
            "image": "2287",
            "ssh_key_id": "p11c-cloud-key",
            "cloud_init_script_id": script_id,
            "organization_id": org,
            "port": 29997,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let server_id = body["server"]["server_id"]
        .as_str()
        .or_else(|| body["server"]["id"].as_str())
        .unwrap_or_else(|| panic!("the 202 answer must carry the server: {body}"))
        .to_owned();
    run_provision_job_to_ssh_wait(
        &state,
        &server_id,
        &job_id,
        "inst-1",
        "127.0.0.1",
        "SECRET-MARKER-p11c-vultr",
    )
    .await;
    {
        use base64::Engine as _;
        let logged = fake_seen(base).await;
        assert!(logged.contains("POST /ssh-keys "), "the key upload happened: {logged}");
        let create = recorded_body(&logged, "POST /instances ");
        assert_eq!(create["label"], json!("p11c-vultr-vm"), "{create}");
        assert_eq!(create["hostname"], json!("p11c-vultr-vm"), "{create}");
        assert_eq!(create["region"], json!("ewr"), "{create}");
        assert_eq!(create["plan"], json!("vhf-1c-1gb"), "{create}");
        assert_eq!(create["os_id"], json!(2287), "{create}");
        assert_eq!(create["sshkey_id"], json!(["key-1"]), "{create}");
        assert_eq!(create["tags"], json!([format!("oxploy-server-id:{server_id}")]), "{create}");
        let encoded = create["user_data"].as_str().unwrap();
        let decoded = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&decoded),
            script_text,
            "the cloud-init script is sent base64-encoded as user_data"
        );
    }
    assert_eq!(raw_http_get(base, "/__set_off").await, "ok");
    Box::pin(assert_cloud_status_off(&state, &server_id, "inst-1")).await;
    let deleted =
        close_job_and_delete_cloud(&state, &server_id, &job_id, base, "DELETE /instances/inst")
            .await;
    assert_eq!(deleted["cloud_server_note"], json!(null), "{deleted}");
}

#[tokio::test]
async fn cloud_api_against_a_fake_digitalocean_full_create_segment_and_status_sync() {
    if skip_without_database().await {
        return;
    }
    let droplet = json!({
        "id": 99, "name": "p11c-do-vm", "status": "active",
        "networks": {"v4": [{"type": "public", "ip_address": "127.0.0.1"}]},
        "region": {"slug": "nyc1"}, "size_slug": "s-1vcpu-1gb",
        "image": {"slug": "ubuntu-24-04-x64"}, "created_at": "2026-01-01T00:00:00Z"
    });
    let mut off_droplet = droplet.clone();
    off_droplet["status"] = json!("off");
    let base = start_fake_cloud(
        vec![
            FakeRoute {
                method: "GET",
                path: "/account",
                status: 200,
                body: json!({"account": {"email": "a@b.c"}}),
            },
            FakeRoute {
                method: "GET",
                path: "/regions",
                status: 200,
                body: json!({"regions": [{"slug": "nyc1", "name": "New York 1", "available": true}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/sizes",
                status: 200,
                body: json!({"sizes": [{"slug": "s-1vcpu-1gb", "vcpus": 1, "memory": 1024, "disk": 25, "regions": ["nyc1"], "available": true}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/images",
                status: 200,
                body: json!({"images": [{"slug": "ubuntu-24-04-x64", "distribution": "Ubuntu", "public": true}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/account/keys",
                status: 200,
                body: json!({"ssh_keys": [{"id": 122, "name": "existing", "public_key": "ssh-ed25519 AAAAC3existing"}]}),
            },
            FakeRoute {
                method: "POST",
                path: "/account/keys",
                status: 201,
                body: json!({"ssh_key": {"id": 123, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3FakeP11c"}}),
            },
            FakeRoute {
                method: "POST",
                path: "/droplets",
                status: 202,
                body: json!({"droplet": droplet.clone()}),
            },
            FakeRoute {
                method: "GET",
                path: "/droplets/99",
                status: 200,
                body: json!({"droplet": droplet.clone()}),
            },
            FakeRoute { method: "DELETE", path: "/droplets/99", status: 204, body: json!(null) },
            FakeRoute {
                method: "GET",
                path: "/droplets",
                status: 200,
                body: json!({"droplets": [droplet.clone()]}),
            },
        ],
        "/droplets/99",
        json!({"droplet": off_droplet}),
    );
    if std::env::var("P11C_CLOUD_CHILD").as_deref() == Ok("digitalocean") {
        let base = std::env::var("OXPLOY_DIGITALOCEAN_API_BASE")
            .unwrap_or_else(|_| panic!("the child must be given the stand-in base"));
        Box::pin(cloud_api_fake_digitalocean_body(&base)).await;
        return;
    }
    spawn_cloud_child(
        "cloud_api_against_a_fake_digitalocean_full_create_segment_and_status_sync",
        "digitalocean",
        "OXPLOY_DIGITALOCEAN_API_BASE",
        &base,
    );
}

async fn cloud_api_fake_digitalocean_body(base: &str) {
    let (state, org) = cloud_child_state().await;
    let token_id = store_cloud_token(&state, &org, "digitalocean", "fake-do").await;
    for (uri, needle) in [
        (format!("/cloud-providers/tokens/{token_id}/regions"), "nyc1"),
        (format!("/cloud-providers/tokens/{token_id}/sizes?region=nyc1"), "s-1vcpu-1gb"),
        (format!("/cloud-providers/tokens/{token_id}/images"), "ubuntu-24-04-x64"),
        (format!("/cloud-providers/tokens/{token_id}/ssh-keys"), "existing"),
    ] {
        let (status, body) = call(&state, "GET", &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.to_string().contains(needle), "{uri} must answer from the stand-in: {body}");
    }
    let script_text = "#!/bin/sh\necho SECRET-MARKER-p11c-do";
    let script_id = create_cloud_script(&state, &org, "p11c-do-init", script_text).await;
    insert_cloud_ssh_key(&state, &org).await;
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11c-do-vm",
            "token_id": token_id,
            "region": "nyc1",
            "size": "s-1vcpu-1gb",
            "image": "ubuntu-24-04-x64",
            "ssh_key_id": "p11c-cloud-key",
            "cloud_init_script_id": script_id,
            "organization_id": org,
            "port": 29996,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let server_id = body["server"]["server_id"]
        .as_str()
        .or_else(|| body["server"]["id"].as_str())
        .unwrap_or_else(|| panic!("the 202 answer must carry the server: {body}"))
        .to_owned();
    run_provision_job_to_ssh_wait(
        &state,
        &server_id,
        &job_id,
        "99",
        "127.0.0.1",
        "SECRET-MARKER-p11c-do",
    )
    .await;
    {
        let logged = fake_seen(base).await;
        assert!(logged.contains("POST /account/keys "), "the key upload happened: {logged}");
        let create = recorded_body(&logged, "POST /droplets ");
        assert_eq!(create["name"], json!("p11c-do-vm"), "{create}");
        assert_eq!(create["region"], json!("nyc1"), "{create}");
        assert_eq!(create["size"], json!("s-1vcpu-1gb"), "{create}");
        assert_eq!(create["image"], json!("ubuntu-24-04-x64"), "{create}");
        assert_eq!(create["ssh_keys"], json!([123]), "{create}");
        assert_eq!(create["tags"], json!([format!("oxploy-server-id:{server_id}")]), "{create}");
        assert_eq!(create["user_data"], json!(script_text), "{create}");
    }
    assert_eq!(raw_http_get(base, "/__set_off").await, "ok");
    Box::pin(assert_cloud_status_off(&state, &server_id, "99")).await;
    let deleted =
        close_job_and_delete_cloud(&state, &server_id, &job_id, base, "DELETE /droplets/99").await;
    assert_eq!(deleted["cloud_server_note"], json!(null), "{deleted}");
}

#[tokio::test]
async fn cloud_api_against_a_fake_hostinger_full_create_segment_and_status_sync() {
    if skip_without_database().await {
        return;
    }
    let machine = json!({
        "id": 77, "hostname": "p11c-hostinger-vm", "state": "running",
        "ipv4": [{"address": "127.0.0.1"}], "data_center_id": 1,
        "plan": "kvm2", "template": {"id": 5},
        "created_at": "2026-01-01T00:00:00Z", "subscription_id": "sub-1"
    });
    let mut off_machine = machine.clone();
    off_machine["state"] = json!("stopped");
    let base = start_fake_cloud(
        vec![
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/virtual-machines",
                status: 200,
                body: json!([]),
            },
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/data-centers",
                status: 200,
                body: json!([{"id": 1, "city": "Vilnius", "location": "LT"}]),
            },
            FakeRoute {
                method: "GET",
                path: "/api/billing/v1/catalog",
                status: 200,
                body: json!([{"id": "hostingercom-vps-kvm2", "metadata": {"cpus": 2, "memory": 2048, "disk": 40960}, "prices": [{"id": "price-item-1"}]}]),
            },
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/templates",
                status: 200,
                body: json!([{"id": 5, "name": "Ubuntu 24.04"}]),
            },
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/public-keys",
                status: 200,
                body: json!([{"id": 3, "name": "oxploy", "key": "ssh-ed25519 AAAAC3FakeP11c"}]),
            },
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/post-install-scripts",
                status: 200,
                body: json!([]),
            },
            FakeRoute {
                method: "POST",
                path: "/api/vps/v1/post-install-scripts",
                status: 201,
                body: json!({"id": 9}),
            },
            FakeRoute {
                method: "POST",
                path: "/api/vps/v1/virtual-machines",
                status: 201,
                body: json!({"virtual_machine": machine.clone()}),
            },
            FakeRoute {
                method: "GET",
                path: "/api/vps/v1/virtual-machines/77",
                status: 200,
                body: machine.clone(),
            },
            FakeRoute {
                method: "DELETE",
                path: "/api/billing/v1/subscriptions/sub-1/auto-renewal/disable",
                status: 204,
                body: json!(null),
            },
        ],
        "/api/vps/v1/virtual-machines/77",
        off_machine,
    );
    if std::env::var("P11C_CLOUD_CHILD").as_deref() == Ok("hostinger") {
        let base = std::env::var("OXPLOY_HOSTINGER_API_BASE")
            .unwrap_or_else(|_| panic!("the child must be given the stand-in base"));
        Box::pin(cloud_api_fake_hostinger_body(&base)).await;
        return;
    }
    spawn_cloud_child(
        "cloud_api_against_a_fake_hostinger_full_create_segment_and_status_sync",
        "hostinger",
        "OXPLOY_HOSTINGER_API_BASE",
        &base,
    );
}

async fn cloud_api_fake_hostinger_body(base: &str) {
    let (state, org) = cloud_child_state().await;
    let token_id = store_cloud_token(&state, &org, "hostinger", "fake-hostinger").await;
    for (uri, needle) in [
        (format!("/cloud-providers/tokens/{token_id}/regions"), "Vilnius"),
        (format!("/cloud-providers/tokens/{token_id}/sizes?region=1"), "price-item-1"),
        (format!("/cloud-providers/tokens/{token_id}/images"), "5"),
        (format!("/cloud-providers/tokens/{token_id}/ssh-keys"), "oxploy"),
    ] {
        let (status, body) = call(&state, "GET", &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.to_string().contains(needle), "{uri} must answer from the stand-in: {body}");
    }
    insert_cloud_ssh_key(&state, &org).await;
    // A cloud-config script is refused for Hostinger before any order is placed.
    let cloud_config_id = create_cloud_script(
        &state,
        &org,
        "p11c-hostinger-config",
        "#cloud-config\nruncmd:\n  - echo hi",
    )
    .await;
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11c-hostinger-vm",
            "token_id": token_id,
            "region": "1",
            "size": "price-item-1",
            "image": "5",
            "ssh_key_id": "p11c-cloud-key",
            "cloud_init_script_id": cloud_config_id,
            "organization_id": org,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("cloud-config"), "{body}");
    let before = fake_seen(base).await;
    assert!(
        !before.lines().any(|line| line.starts_with("POST /api/vps/v1/virtual-machines")),
        "a refused cloud-config must not order a machine: {before}"
    );

    let script_text = "#!/bin/sh\necho SECRET-MARKER-p11c-hostinger";
    let script_id = create_cloud_script(&state, &org, "p11c-hostinger-init", script_text).await;
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11c-hostinger-vm",
            "token_id": token_id,
            "region": "1",
            "size": "price-item-1",
            "image": "5",
            "ssh_key_id": "p11c-cloud-key",
            "cloud_init_script_id": script_id,
            "organization_id": org,
            "port": 29995,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let server_id = body["server"]["server_id"]
        .as_str()
        .or_else(|| body["server"]["id"].as_str())
        .unwrap_or_else(|| panic!("the 202 answer must carry the server: {body}"))
        .to_owned();
    run_provision_job_to_ssh_wait(
        &state,
        &server_id,
        &job_id,
        "77",
        "127.0.0.1",
        "SECRET-MARKER-p11c-hostinger",
    )
    .await;
    {
        let logged = fake_seen(base).await;
        let script_post = recorded_body(&logged, "POST /api/vps/v1/post-install-scripts ");
        assert_eq!(script_post["name"], json!(format!("oxploy-{server_id}")), "{script_post}");
        assert_eq!(script_post["content"], json!(script_text), "{script_post}");
        let create = recorded_body(&logged, "POST /api/vps/v1/virtual-machines ");
        assert_eq!(create["item_id"], json!("price-item-1"), "{create}");
        assert_eq!(create["setup"]["data_center_id"], json!(1), "{create}");
        assert_eq!(create["setup"]["template_id"], json!(5), "{create}");
        assert_eq!(create["setup"]["ssh_keys"], json!(["ssh-ed25519 AAAAC3FakeP11c"]), "{create}");
        assert_eq!(create["setup"]["enable_backups"], json!(false), "{create}");
        assert_eq!(create["setup"]["post_install_script_id"], json!(9), "{create}");
    }
    assert_eq!(raw_http_get(base, "/__set_off").await, "ok");
    Box::pin(assert_cloud_status_off(&state, &server_id, "77")).await;
    let deleted = close_job_and_delete_cloud(
        &state,
        &server_id,
        &job_id,
        base,
        "DELETE /api/billing/v1/subscriptions/sub-1/auto-renewal/disable",
    )
    .await;
    assert!(
        deleted["cloud_server_note"].as_str().unwrap_or_default().contains("not to renew"),
        "the delete answer says the machine is only not renewed: {deleted}"
    );
}

#[tokio::test]
async fn terminal_refusal_is_audited_and_forwarded_for_is_ignored() {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    if skip_without_database().await {
        return;
    }
    let state = state().await;
    let org = new_organization(&state).await;
    insert_server(&state, "srv-term-audit", "127.0.0.1", 22, &org).await;
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-term-audit/security/terminal",
        json!({"enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A refused upgrade is written to the audit log as terminal.denied.
    let status_code = ws_upgrade_status(&state, "/ws/terminal?server_id=srv-term-audit").await;
    assert_eq!(status_code, 403, "a disabled terminal must refuse the upgrade");
    let rows = oxploy_infra::db::entities::audit_log::Entity::find()
        .filter(oxploy_infra::db::entities::audit_log::Column::Action.eq("terminal.denied"))
        .all(&state.db)
        .await
        .unwrap();
    assert!(
        rows.iter().any(|row| row.resource_id.as_deref() == Some("srv-term-audit")
            && row.user_id.is_some()
            && row.metadata.as_deref().unwrap_or_default().contains("terminal disabled")),
        "the refusal must be in the audit log: {rows:?}"
    );

    // X-Forwarded-For is not read: with only the forwarded address allowed,
    // the real peer (127.0.0.1) is still refused.
    let (status, body) = call_json(
        &state,
        "PUT",
        "/servers/srv-term-audit/security/terminal",
        json!({"enabled": true, "allowedIps": ["10.9.8.7"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let status_code = ws_upgrade_forwarded_status(&state).await;
    assert_eq!(status_code, 403, "a forwarded address must not let the peer in");
}

/// Like [`ws_upgrade_status`], but the upgrade carries an
/// `X-Forwarded-For` naming an allowed address.
async fn ws_upgrade_forwarded_status(state: &AppState) -> u16 {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = routers::build_ws_router(state.clone()).with_state(state.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!(
        "GET /ws/terminal?server_id=srv-term-audit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: __Host-oxploy_session={AUTH_TOKEN}\r\nX-Forwarded-For: 10.9.8.7\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 4096];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf)).await;
    server.abort();
    let n = read.map_or(0, |result| result.unwrap_or(0));
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    head.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// P11 follow-up (verify/p11c): live terminal WebSockets against a real Docker
// daemon (SRV-020 audit rows, DCK-017 attach, SRV-028 named sessions and the
// run-command API, SRV-029 resize and SRV-030 streaming bounds).
// ---------------------------------------------------------------------------

type TestSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start_ws_router(state: &AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = routers::build_ws_router(state.clone()).with_state(state.clone());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("ws://{address}"), task)
}

async fn ws_connect(base: &str, path: &str, token: &str) -> TestSocket {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
    let mut request = format!("{base}{path}").into_client_request().unwrap();
    request.headers_mut().insert(
        "cookie",
        http::HeaderValue::from_str(&format!("__Host-oxploy_session={token}")).unwrap(),
    );
    let (socket, _response) = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .unwrap_or_else(|_| panic!("the WebSocket handshake to {path} timed out"))
    .unwrap_or_else(|error| panic!("the WebSocket handshake to {path} failed: {error}"));
    socket
}

async fn ws_send_text(socket: &mut TestSocket, text: &str) {
    use futures_util::SinkExt as _;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(text.to_owned().into()))
        .await
        .unwrap();
}

async fn ws_read_until(socket: &mut TestSocket, needle: &str, wait: std::time::Duration) -> String {
    use futures_util::StreamExt as _;
    let deadline = tokio::time::Instant::now() + wait;
    let mut received = String::new();
    while !received.contains(needle) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, socket.next()).await {
            Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text)))) => {
                received.push_str(&text);
            }
            Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Binary(bytes)))) => {
                received.push_str(&String::from_utf8_lossy(&bytes));
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => {
                panic!("the terminal socket failed: {error}; received {received:?}");
            }
            Ok(None) | Err(_) => break,
        }
    }
    received
}

async fn ws_close(mut socket: TestSocket) {
    // Send the close frame and take the server's reply before dropping
    // the socket: dropped at once, the stream can end before the server
    // reads the frame, and it then audits "the connection was lost"
    // instead of "closed by the client".
    use futures_util::StreamExt as _;
    let _ = socket.close(None).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), socket.next()).await;
}

fn run_tty_container(clean: &mut DockerCleanup, name: &str) -> String {
    clean.add(&["rm", "-f", name]);
    let (ok, output) =
        docker_cli(&["run", "-d", "-i", "-t", "--name", name, "busybox:stable", "sh"]);
    assert!(ok, "docker run -it {name} failed: {output}");
    let (ok, id) = docker_cli(&["inspect", "-f", "{{.Id}}", name]);
    assert!(ok, "docker inspect {name} failed: {id}");
    id.trim().to_owned()
}

async fn wait_for_audit_row(
    state: &AppState,
    action: &str,
    needle: &str,
) -> Vec<oxploy_infra::db::entities::audit_log::Model> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    for _ in 0..80 {
        let rows = oxploy_infra::db::entities::audit_log::Entity::find()
            .filter(oxploy_infra::db::entities::audit_log::Column::Action.eq(action))
            .all(&state.db)
            .await
            .unwrap();
        let matching: Vec<_> = rows
            .into_iter()
            .filter(|row| row.metadata.as_deref().unwrap_or_default().contains(needle))
            .collect();
        if !matching.is_empty() {
            return matching;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("no audit row {action} carrying {needle:?} was written");
}

async fn insert_member_session(state: &AppState, user_id: &str, email: &str, token: &str) {
    use chrono::Utc;
    let now = Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Member".to_string()),
        last_name: Set("Test".to_string()),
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
        role: Set("member".to_string()),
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
    .insert(&state.db)
    .await
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(format!("session-{user_id}")),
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
    .insert(&state.db)
    .await
    .unwrap();
}

async fn wait_for_session_cols(state: &AppState, session_id: &str, cols: u16, rows: u16) -> Value {
    let mut last = json!(null);
    for _ in 0..80 {
        let (status, body) = call(state, "GET", &format!("/terminals/{session_id}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["cols"] == json!(cols) && body["rows"] == json!(rows) {
            return body;
        }
        last = body;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the terminal session never took {cols}x{rows}: {last}");
}

#[tokio::test]
async fn terminal_live_connection_audit_and_attach_to_a_container() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let name = unique_docker_name("attach");
    let container_id = run_tty_container(&mut clean, &name);
    let (ws_base, ws_task) = start_ws_router(&state).await;

    // SRV-020: a live terminal connection writes terminal.connect and
    // terminal.disconnect audit rows with the container in their metadata.
    let mut attached = ws_connect(
        &ws_base,
        &format!("/ws/docker-container-terminal/{container_id}?mode=attach"),
        AUTH_TOKEN,
    )
    .await;
    ws_send_text(&mut attached, "echo attach-ws-ok\n").await;
    let seen =
        ws_read_until(&mut attached, "attach-ws-ok", std::time::Duration::from_secs(20)).await;
    assert!(seen.contains("attach-ws-ok"), "attach must relay the main process: {seen:?}");
    let connected = wait_for_audit_row(&state, "terminal.connect", &container_id).await;
    assert!(
        connected.iter().any(|row| row.user_id.as_deref() == Some(TEST_ADMIN_USER_ID)),
        "the connect row names the user: {connected:?}"
    );
    ws_close(attached).await;
    let disconnected = wait_for_audit_row(&state, "terminal.disconnect", &container_id).await;
    assert!(
        disconnected.iter().any(|row| row
            .metadata
            .as_deref()
            .unwrap_or_default()
            .contains("closed by the client")),
        "the disconnect row says why the session ended: {disconnected:?}"
    );

    // DCK-017: a named session in attach mode joins the same main process.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals",
        json!({"name": "attach-session", "container_id": container_id, "mode": "attach"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["mode"], json!("attach"), "{body}");
    let session_id = body["id"].as_str().unwrap().to_owned();
    let mut named = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    ws_send_text(&mut named, "echo attach-named-ok\n").await;
    let seen =
        ws_read_until(&mut named, "attach-named-ok", std::time::Duration::from_secs(20)).await;
    assert!(
        seen.contains("attach-named-ok"),
        "the named attach session must relay output: {seen:?}"
    );
    ws_close(named).await;
    let (status, body) =
        call_json(&state, "DELETE", &format!("/terminals/{session_id}"), json!({"confirm": true}))
            .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    ws_task.abort();
}

#[tokio::test]
async fn terminal_named_session_shared_scrollback_permissions_and_execute_audit() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let name = unique_docker_name("session");
    let container_id = run_sleep_container(&mut clean, &name, &[]);
    let (ws_base, ws_task) = start_ws_router(&state).await;

    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals",
        json!({"name": "shared", "container_id": container_id, "cols": 80, "rows": 24}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let session_id = body["id"].as_str().unwrap().to_owned();

    // A browser types, leaves, and a later browser reads the scrollback and
    // goes on typing: the session outlives the socket that started it.
    let mut first = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    ws_send_text(&mut first, "echo first-line\n").await;
    let seen = ws_read_until(&mut first, "first-line", std::time::Duration::from_secs(20)).await;
    assert!(seen.contains("first-line"), "the session shell answers: {seen:?}");
    ws_close(first).await;

    let mut second = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    let replay = ws_read_until(&mut second, "first-line", std::time::Duration::from_secs(20)).await;
    assert!(
        replay.contains("first-line"),
        "a reconnecting browser reads the scrollback: {replay:?}"
    );
    ws_send_text(&mut second, "echo after-reconnect\n").await;
    let seen =
        ws_read_until(&mut second, "after-reconnect", std::time::Duration::from_secs(20)).await;
    assert!(seen.contains("after-reconnect"), "the session goes on after reconnect: {seen:?}");
    let (status, body) = call(&state, "GET", &format!("/terminals/{session_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"]["state"], json!("running"), "{body}");
    ws_close(second).await;

    // Two browsers attached at once both see what either types.
    let mut left = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    let _ = ws_read_until(&mut left, "after-reconnect", std::time::Duration::from_secs(20)).await;
    let mut right = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    let _ = ws_read_until(&mut right, "after-reconnect", std::time::Duration::from_secs(20)).await;
    ws_send_text(&mut left, "echo both-see-me\n").await;
    let left_seen =
        ws_read_until(&mut left, "both-see-me", std::time::Duration::from_secs(20)).await;
    let right_seen =
        ws_read_until(&mut right, "both-see-me", std::time::Duration::from_secs(20)).await;
    assert!(left_seen.contains("both-see-me"), "the typing browser sees it: {left_seen:?}");
    assert!(right_seen.contains("both-see-me"), "the other browser sees it too: {right_seen:?}");
    ws_close(left).await;
    ws_close(right).await;

    // SRV-028: one run through the API answers and leaves one audit row.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals/execute",
        json!({"container_id": container_id, "command": "echo exec-audit-ok"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["exit_code"], json!(0), "{body}");
    assert_eq!(body["timed_out"], json!(false), "{body}");
    assert_eq!(body["truncated"], json!(false), "{body}");
    assert!(body["stdout"].as_str().unwrap_or_default().contains("exec-audit-ok"), "{body}");
    let executed = wait_for_audit_row(&state, "terminal.execute", "echo exec-audit-ok").await;
    let matching: Vec<_> = executed
        .iter()
        .filter(|row| row.metadata.as_deref().unwrap_or_default().contains("echo exec-audit-ok"))
        .collect();
    assert_eq!(matching.len(), 1, "one run leaves one audit row: {executed:?}");
    let metadata = matching[0].metadata.as_deref().unwrap_or_default();
    assert!(metadata.contains("\"exit_code\":0"), "{metadata}");
    assert!(metadata.contains("\"timed_out\":false"), "{metadata}");

    // A role without terminal access is refused on every route of the step.
    insert_member_session(&state, "p11c-member", "p11c-member@example.com", "p11c-member-token")
        .await;
    for (method, uri, body) in [
        ("GET", "/terminals".to_string(), None),
        (
            "POST",
            "/terminals".to_string(),
            Some(json!({"name": "denied", "container_id": container_id})),
        ),
        (
            "POST",
            "/terminals/execute".to_string(),
            Some(json!({"container_id": container_id, "command": "echo no"})),
        ),
        ("DELETE", format!("/terminals/{session_id}"), Some(json!({"confirm": true}))),
    ] {
        let (status, answer) = send_as(&state, "p11c-member-token", method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
    }
    let upgrade =
        ws_upgrade_status_as(&state, &format!("/ws/terminals/{session_id}"), "p11c-member-token")
            .await;
    assert_eq!(upgrade, 403, "a role without terminal access must not attach to a session");

    let (status, body) =
        call_json(&state, "DELETE", &format!("/terminals/{session_id}"), json!({"confirm": true}))
            .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    ws_task.abort();
}

#[tokio::test]
async fn terminal_resize_reaches_the_container_shell_and_named_session_size() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let sleep_name = unique_docker_name("resize");
    let sleep_id = run_sleep_container(&mut clean, &sleep_name, &[]);
    let tty_name = unique_docker_name("resizetty");
    let tty_id = run_tty_container(&mut clean, &tty_name);
    let (ws_base, ws_task) = start_ws_router(&state).await;

    // Exec socket: the resize control message resizes the exec PTY and is
    // never typed into the shell.
    let mut exec =
        ws_connect(&ws_base, &format!("/ws/docker-container-terminal/{sleep_id}"), AUTH_TOKEN)
            .await;
    ws_send_text(&mut exec, "echo exec-ready\n").await;
    let _ = ws_read_until(&mut exec, "exec-ready", std::time::Duration::from_secs(20)).await;
    ws_send_text(&mut exec, r#"{"type":"resize","cols":111,"rows":37}"#).await;
    ws_send_text(&mut exec, "stty size\n").await;
    let sized = ws_read_until(&mut exec, "37 111", std::time::Duration::from_secs(20)).await;
    assert!(sized.contains("37 111"), "the exec shell must take the size: {sized:?}");
    assert!(!sized.contains("\"type\":\"resize\""), "resize must not be typed: {sized:?}");
    ws_close(exec).await;

    // Attach socket: the same message resizes the main process's TTY.
    let mut attach = ws_connect(
        &ws_base,
        &format!("/ws/docker-container-terminal/{tty_id}?mode=attach"),
        AUTH_TOKEN,
    )
    .await;
    ws_send_text(&mut attach, "echo attach-ready\n").await;
    let _ = ws_read_until(&mut attach, "attach-ready", std::time::Duration::from_secs(20)).await;
    ws_send_text(&mut attach, r#"{"type":"resize","cols":99,"rows":29}"#).await;
    ws_send_text(&mut attach, "stty size\n").await;
    let sized = ws_read_until(&mut attach, "29 99", std::time::Duration::from_secs(20)).await;
    assert!(sized.contains("29 99"), "the attached main process must take the size: {sized:?}");
    assert!(!sized.contains("\"type\":\"resize\""), "resize must not be typed: {sized:?}");
    ws_close(attach).await;

    // A named session has one size: the last one a browser attached to it
    // asked for, reflected in its view and in the shell itself.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals",
        json!({"name": "resize-session", "container_id": sleep_id, "cols": 80, "rows": 24}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["cols"], json!(80), "{body}");
    assert_eq!(body["rows"], json!(24), "{body}");
    let session_id = body["id"].as_str().unwrap().to_owned();
    let mut first = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    ws_send_text(&mut first, r#"{"type":"resize","cols":100,"rows":30}"#).await;
    let _ = wait_for_session_cols(&state, &session_id, 100, 30).await;
    let mut second = ws_connect(&ws_base, &format!("/ws/terminals/{session_id}"), AUTH_TOKEN).await;
    ws_send_text(&mut second, r#"{"type":"resize","cols":120,"rows":40}"#).await;
    let view = wait_for_session_cols(&state, &session_id, 120, 40).await;
    assert_eq!(view["cols"], json!(120), "{view}");
    assert_eq!(view["rows"], json!(40), "{view}");
    ws_send_text(&mut second, "stty size\n").await;
    let sized = ws_read_until(&mut second, "40 120", std::time::Duration::from_secs(20)).await;
    assert!(sized.contains("40 120"), "the session shell takes the last size asked: {sized:?}");
    assert!(!sized.contains("\"type\":\"resize\""), "resize must not be typed: {sized:?}");
    ws_close(first).await;
    ws_close(second).await;
    let (status, body) =
        call_json(&state, "DELETE", &format!("/terminals/{session_id}"), json!({"confirm": true}))
            .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    ws_task.abort();
}

#[tokio::test]
async fn terminal_execute_bounds_and_ends_the_command_in_a_container() {
    if skip_without_docker().await || skip_without_database().await {
        return;
    }
    if !ensure_busybox() {
        return;
    }
    let state = state().await;
    let mut clean = DockerCleanup::new();
    let name = unique_docker_name("execbounds");
    let container_id = run_sleep_container(&mut clean, &name, &[]);

    // Several MiB written to both streams: the answer holds only the first
    // 64 KiB of each and says it was truncated.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals/execute",
        json!({
            "container_id": container_id,
            "command": "dd if=/dev/zero bs=1024 count=200 2>/dev/null | tr '\\000' 'x'; dd if=/dev/zero bs=1024 count=200 2>/dev/null | tr '\\000' 'y' >&2",
            "timeout_secs": 30,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["exit_code"], json!(0), "{body}");
    assert_eq!(body["timed_out"], json!(false), "{body}");
    assert_eq!(body["truncated"], json!(true), "{body}");
    let stdout = body["stdout"].as_str().unwrap_or_default();
    let stderr = body["stderr"].as_str().unwrap_or_default();
    assert_eq!(stdout.len(), 64 * 1024, "stdout is bounded to 64 KiB");
    assert_eq!(stderr.len(), 64 * 1024, "stderr is bounded to 64 KiB");
    assert!(stdout.bytes().all(|byte| byte == b'x'), "stdout holds the start");
    assert!(stderr.bytes().all(|byte| byte == b'y'), "stderr holds the start");

    // A command still running when the API stops waiting is ended in the
    // container, and nothing of its output is answered.
    let (status, body) = call_json(
        &state,
        "POST",
        "/terminals/execute",
        json!({
            "container_id": container_id,
            "command": "trap '' TERM; exec sleep 60",
            "timeout_secs": 1,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["timed_out"], json!(true), "{body}");
    assert_eq!(body["exit_code"], json!(null), "{body}");
    assert_eq!(body["stdout"], json!(""), "{body}");
    assert_eq!(body["stderr"], json!(""), "{body}");
    // Nothing of the command is left running in the container (it ignored
    // TERM, so the KILL after the grace ended it).
    let (ok, ps) = docker_cli(&[
        "exec",
        &container_id,
        "sh",
        "-c",
        "for p in /proc/[0-9]*; do tr '\\0' ' ' < \"$p/cmdline\" 2>/dev/null; echo; done",
    ]);
    assert!(ok, "listing the container processes failed: {ps}");
    assert!(
        !ps.contains("sleep 60"),
        "the timed-out command must not still run in the container: {ps}"
    );
}

// ---------------------------------------------------------------------------
// P11 follow-up (verify/p11d): a real transfer between two instances and a
// cloud server provisioned to ready, each against a real SSH machine made
// of a container on the test daemon. Both run in a child process (as the
// cloud tests above do) because the SSH known_hosts path and the provider
// base URL come from the environment of the process, and the parent keeps
// serving the fake provider while the child works. Nothing here touches
// the shared testbed daemon of the development machine: where there is no
// daemon to build the SSH container on, the test says so and skips.
// ---------------------------------------------------------------------------

fn p11d_run_ok(program: &str, args: &[&str]) -> String {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("running {program} {args:?}: {error}"));
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{program} {args:?} failed: {text}");
    text
}

/// A fresh SSH key pair made by `ssh-keygen` in a temporary directory
/// (removed by the caller), as (private, public).
fn p11d_make_keypair() -> (std::path::PathBuf, String, String) {
    let dir = std::env::temp_dir().join(format!(
        "p11d-keys-{}-{}",
        std::process::id(),
        unique_docker_name("k")
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("id_ed25519");
    p11d_run_ok(
        "ssh-keygen",
        &["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap(), "-C", "p11d-test"],
    );
    let private = std::fs::read_to_string(&key).unwrap();
    let public = std::fs::read_to_string(format!("{}.pub", key.display())).unwrap();
    (dir, private, public)
}

/// An SSH machine on the test daemon: an Alpine container running sshd
/// (plain, for the transfer) or the Docker-in-Docker image running sshd
/// and dockerd (for cloud provisioning, which installs Docker and starts
/// the proxy there). Removed with its image on drop.
struct P11dSshMachine {
    name: String,
    image: String,
    port: u16,
}

impl P11dSshMachine {
    fn start(public_key: &str, with_dockerd: bool) -> Self {
        let uniq = unique_docker_name(if with_dockerd { "cld" } else { "xfer" });
        let name = format!("p11d-{uniq}");
        let image = format!("oxploy-p11d-sshd-{uniq}");
        let dir = std::env::temp_dir().join(format!("p11d-sshd-{}-{uniq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("authorized_keys"), public_key).unwrap();
        let dockerfile = if with_dockerd {
            "FROM docker:28-dind\nRUN apk add --no-cache openssh-server\nRUN ssh-keygen -A\nRUN mkdir -p /root/.ssh && chmod 700 /root/.ssh\nCOPY authorized_keys /root/.ssh/authorized_keys\nRUN chmod 600 /root/.ssh/authorized_keys\nCMD [\"sh\", \"-c\", \"/usr/sbin/sshd -E /var/log/sshd.log -o PermitRootLogin=prohibit-password -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o AllowStreamLocalForwarding=yes -o AllowTcpForwarding=yes; exec /usr/local/bin/dockerd-entrypoint.sh --tls=false --insecure-registry=172.16.0.0/12 --insecure-registry=10.0.0.0/8 --insecure-registry=192.168.0.0/16\"]\n"
        } else {
            "FROM alpine:3.21\nRUN apk add --no-cache openssh-server openssh-client\nRUN ssh-keygen -A\nRUN mkdir -p /root/.ssh && chmod 700 /root/.ssh\nCOPY authorized_keys /root/.ssh/authorized_keys\nRUN chmod 600 /root/.ssh/authorized_keys\nCMD [\"/usr/sbin/sshd\", \"-D\", \"-E\", \"/var/log/sshd.log\", \"-o\", \"PermitRootLogin=prohibit-password\", \"-o\", \"PasswordAuthentication=no\", \"-o\", \"KbdInteractiveAuthentication=no\"]\n"
        };
        std::fs::write(dir.join("Dockerfile"), dockerfile).unwrap();
        oxploy_test_support::containers::say(&format!("p11d-ssh-machine: building {image}"));
        p11d_run_ok("docker", &["build", "-q", "-t", &image, dir.to_str().unwrap()]);
        oxploy_test_support::containers::say(&format!(
            "p11d-ssh-machine: built {image}, starting {name}"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut run_args: Vec<&str> = vec!["run", "-d", "--name", &name, "-p", "127.0.0.1::22"];
        if with_dockerd {
            run_args.push("--privileged");
        }
        run_args.push(&image);
        p11d_run_ok("docker", &run_args);
        let ports = p11d_run_ok("docker", &["port", &name, "22/tcp"]);
        let port: u16 = ports
            .trim()
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("docker port answered {ports:?}, no port in it"));
        let machine = Self { name, image, port };
        // sshd answers when the key lets in: ask with the ssh CLI until it
        // does, through the same door the product will use.
        machine.wait_for_ssh(public_key);
        if with_dockerd {
            machine.wait_for_docker();
        }
        machine
    }

    /// Wait until the DinD machine's own dockerd answers, not only sshd.
    ///
    /// Provisioning used to race this: sshd is up at once, dockerd (started
    /// by the image entrypoint after sshd) takes seconds, and a provision
    /// that found the docker CLI but no answering daemon started a second
    /// dockerd by hand to fight the entrypoint's for the socket and data
    /// directory -- which read as "Docker installation failed", or left a
    /// node whose swarm init hung (CLD-002). Health-checking the daemon
    /// here is what makes the machine the deterministic stand-in for a
    /// cloud VM whose dockerd is already running when ssh answers.
    fn wait_for_docker(&self) {
        for _ in 0..180 {
            let (ok, _) = docker_cli(&["exec", &self.name, "docker", "info"]);
            if ok {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        panic!("dockerd never answered in {}", self.name);
    }

    fn wait_for_ssh(&self, _public_key: &str) {
        // The container is up when sshd runs inside it; the product's own
        // retries in wait loops cover the last moment of its starting.
        for _ in 0..30 {
            let (ok, _) = docker_cli(&["exec", &self.name, "pgrep", "sshd"]);
            if ok {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        panic!("sshd never ran in {}", self.name);
    }

    /// Run a shell script in the machine as root, as `docker exec` does.
    fn exec(&self, script: &str) -> String {
        let (_ok, out) = docker_cli(&["exec", &self.name, "sh", "-c", script]);
        out
    }
}

impl Drop for P11dSshMachine {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker").args(["rm", "-f", &self.name]).output();
        let _ = std::process::Command::new("docker").args(["rmi", &self.image]).output();
    }
}

/// Run this test binary again as a child (the marker env names which
/// body it runs), live on this process's stdout so a failure or a hang
/// is readable in the log as it happens, killed after `timeout_secs` so
/// a stuck child fails this test instead of the whole job.
fn p11d_run_child(test_name: &str, envs: &[(&str, &str)], timeout_secs: u64) {
    let exe = std::env::current_exe().unwrap();
    let mut command = std::process::Command::new(exe);
    command.args([test_name, "--exact", "--nocapture"]);
    for (name, value) in envs {
        command.env(name, value);
    }
    let mut child = command.spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait().unwrap() {
            Some(status) => {
                assert!(status.success(), "the {test_name} child process failed with {status}");
                return;
            }
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                panic!(
                    "the {test_name} child process timed out after {timeout_secs}s and was killed"
                );
            }
            None => std::thread::sleep(std::time::Duration::from_secs(2)),
        }
    }
}

/// Point a test state's data directory at `dir` (state creation itself is
/// `state()`'s, whose key setup the child then replaces like the cloud
/// child's).
fn p11d_point_at(state: &mut AppState, dir: &str) {
    std::fs::create_dir_all(dir).unwrap();
    state.config = std::sync::Arc::new(oxploy_api::state::AppConfig {
        data_dir: dir.to_owned(),
        ..Default::default()
    });
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap();
    let key = oxploy_auth::parse_key(&hex).unwrap();
    state.encryption_key = Some(std::sync::Arc::new(key));
}

#[tokio::test]
async fn server_transfer_between_two_instances_moves_the_bundle() {
    if skip_without_database().await {
        return;
    }
    if !docker_cli_available() {
        oxploy_test_support::containers::say(
            "SKIP: no docker daemon for the transfer SSH machine, so it did not run",
        );
        return;
    }
    if std::env::var("P11D_TRANSFER_CHILD").as_deref() == Ok("1") {
        p11d_transfer_body().await;
        return;
    }
    let base = std::env::temp_dir()
        .join(format!("p11d-transfer-{}-{}", std::process::id(), unique_docker_name("base")))
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(&base).unwrap();
    p11d_run_child(
        "server_transfer_between_two_instances_moves_the_bundle",
        &[
            ("P11D_TRANSFER_CHILD", "1"),
            ("OXPLOY_DATA_DIR", &base),
            ("OXPLOY_DATA_KEY", P11C_DATA_KEY),
        ],
        600,
    );
    let _ = std::fs::remove_dir_all(&base);
}

async fn p11d_transfer_body() {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(
            |_| {
                tracing_subscriber::EnvFilter::new(
                    "warn,oxploy_api=info,oxploy_infra=info,oxploy_jobs=info",
                )
            },
        ))
        .try_init();
    let base = std::env::var("OXPLOY_DATA_DIR").unwrap();
    let (key_dir, private_pem, public_line) = p11d_make_keypair();
    let machine = P11dSshMachine::start(public_line.trim(), false);
    oxploy_test_support::containers::say(&format!(
        "p11d-transfer: SSH machine {} up on port {}",
        machine.name, machine.port
    ));
    // A process on the server that must survive the transfer untouched.
    let started =
        machine.exec("sleep 300 >/dev/null 2>&1 & echo $! > /tmp/p11d-app.pid; echo started");
    assert!(started.contains("started"), "the sleeper did not start: {started}");

    // The source instance: a server row for the machine, with the key of
    // this instance on it, and an application on that server.
    let mut source = state().await;
    p11d_point_at(&mut source, &format!("{base}/source"));
    let source_org = new_organization(&source).await;
    let source_key_id = "p11d-transfer-key";
    {
        use sea_orm::ActiveModelTrait;
        oxploy_infra::db::entities::ssh_key::ActiveModel {
            ssh_key_id: Set(source_key_id.to_string()),
            private_key: Set(private_pem.clone()),
            public_key: Set(public_line.trim().to_owned()),
            name: Set(source_key_id.to_string()),
            description: Set(None),
            created_at: Set(chrono::Utc::now().naive_utc().to_string()),
            last_used_at: Set(None),
            organization_id: Set(source_org.clone()),
        }
        .insert(&source.db)
        .await
        .unwrap();
    }
    insert_server(&source, "srv-transfer", "127.0.0.1", i32::from(machine.port), &source_org).await;
    {
        use sea_orm::EntityTrait;
        let model = oxploy_infra::db::entities::server::Entity::find_by_id("srv-transfer")
            .one(&source.db)
            .await
            .unwrap()
            .unwrap();
        let mut active: oxploy_infra::db::entities::server::ActiveModel = model.into();
        active.ssh_key_id = Set(Some(source_key_id.to_owned()));
        active.update(&source.db).await.unwrap();
    }
    let app_id = new_application(&source, &source_org, "transferapp").await;
    set_application_server(&source, &app_id, Some("srv-transfer")).await;

    // The target instance: its own database and an API key of its admin.
    let mut target = state().await;
    p11d_point_at(&mut target, &format!("{base}/target"));
    let target_org = new_organization(&target).await;
    let raw_key = oxploy_auth::api_key::generate_api_key("oxploy").unwrap();
    {
        use sea_orm::ActiveModelTrait;
        let now = chrono::Utc::now().naive_utc();
        let body = raw_key.strip_prefix("oxploy_").unwrap();
        oxploy_infra::db::entities::api_key::ActiveModel {
            id: Set("p11d-target-key".to_string()),
            name: Set(Some("p11d-target-key".to_string())),
            start: Set(Some(body[..8].to_string())),
            prefix: Set(Some(body[..8].to_string())),
            key: Set(oxploy_auth::hash_api_key(&raw_key)),
            config_id: Set("default".to_string()),
            reference_id: Set(TEST_ADMIN_USER_ID.to_string()),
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
            scopes: Set(None),
            legacy_root_warning: Set(false),
            limit_projects: Set(None),
            limit_services: Set(None),
            expiration_warning_sent_at: Set(None),
        }
        .insert(&target.db)
        .await
        .unwrap();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_url = format!("http://{}", listener.local_addr().unwrap());
    // Nested under /api/v1 as the real server mounts it: the transfer
    // job's client addresses the target at /api/v1/servers/import.
    let target_app = axum::Router::new()
        .nest("/api/v1", routers::build_api_v1(&target).with_state(target.clone()));
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            target_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });

    // The check the job will make of the target, called directly first:
    // its exact error (if any) is the difference between the target's
    // import_check and a generic 500 from the route.
    match oxploy_infra::server::transfer::import_check(&target.db, "srv-transfer", &target_org)
        .await
    {
        Ok(check) => oxploy_test_support::containers::say(&format!(
            "p11d-transfer: direct import_check ok, export {}",
            check.export_id
        )),
        Err(error) => oxploy_test_support::containers::say(&format!(
            "p11d-transfer: direct import_check failed: {error}"
        )),
    }

    // The route queues the transfer; the job then runs it, as the queued
    // worker would.
    let (status, body) = call_json(
        &source,
        "POST",
        "/servers/srv-transfer/transfer",
        json!({"target_url": target_url, "target_token": raw_key, "confirm": true}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let job = oxploy_jobs::server_transfer::ServerTransferJob::new(
        "srv-transfer",
        &target_url,
        "",
        &format!("{base}/source"),
        &raw_key,
    )
    .unwrap();
    let outcome = match tokio::time::timeout(
        std::time::Duration::from_secs(300),
        oxploy_jobs::server_transfer::run(&source.db, &job_id, &job),
    )
    .await
    {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => {
            // Say what each side recorded before failing: the job log on
            // the source, the import row and the transfer row.
            if let Ok(log) = oxploy_jobs::server_patching::JobLog::new(
                &format!("{base}/source"),
                Some("srv-transfer"),
                &job_id,
            ) {
                let text = std::fs::read_to_string(log.path()).unwrap_or_default();
                oxploy_test_support::containers::say(&format!("p11d-transfer: job log:\n{text}"));
            }
            if let Ok(imports) =
                oxploy_infra::db::entities::server_import::Entity::find().all(&target.db).await
            {
                for row in &imports {
                    oxploy_test_support::containers::say(&format!(
                        "p11d-transfer: import {} status {} error {:?}",
                        row.export_id, row.status, row.error
                    ));
                }
            }
            panic!("the transfer job failed: {error}");
        }
        Err(elapsed) => panic!("the transfer job timed out: {elapsed}"),
    };
    assert!(outcome.own_key_removed, "the outcome says the source key was taken out");
    oxploy_test_support::containers::say("p11d-transfer: job done, checking both instances");

    // The target holds the server and its application, claimed, reached
    // with the key it made in the check.
    let target_server = oxploy_infra::db::entities::server::Entity::find_by_id("srv-transfer")
        .one(&target.db)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("the target has no server row"));
    assert_eq!(target_server.organization_id, target_org, "taken under the asking organization");
    assert_eq!(target_server.ip_address, "127.0.0.1");
    assert_eq!(i32::from(target_server.port), i32::from(machine.port));
    let target_key_id =
        target_server.ssh_key_id.clone().unwrap_or_else(|| panic!("the target row names its key"));
    assert_ne!(target_key_id, source_key_id, "the target key is not the source key");
    let target_apps = oxploy_infra::db::entities::application::Entity::find()
        .filter(oxploy_infra::db::entities::application::Column::ServerId.eq("srv-transfer"))
        .all(&target.db)
        .await
        .unwrap();
    assert_eq!(target_apps.len(), 1, "the target holds exactly the transferred application");
    assert_eq!(target_apps[0].application_id, app_id, "it is the source's application");
    let import_row =
        oxploy_infra::db::entities::server_import::Entity::find_by_id(outcome.export_id.clone())
            .one(&target.db)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(import_row.status, "claimed", "the target import stands claimed");
    let transfer_row =
        oxploy_infra::db::entities::server_transfer::Entity::find_by_id("srv-transfer")
            .one(&source.db)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(transfer_row.status, "transferred", "the source row stands transferred");

    // authorized_keys on the machine: the target key in, the source key out.
    let keys = machine.exec("cat /root/.ssh/authorized_keys");
    let source_blob = public_line.split_whitespace().nth(1).unwrap_or_default();
    assert!(!keys.contains(source_blob), "the source key is still let in: {keys}");
    assert!(keys.contains("oxploy-import"), "the target key was let in: {keys}");
    // And the process that was running on the machine never stopped.
    let alive = machine.exec("kill -0 $(cat /tmp/p11d-app.pid) && echo alive");
    assert!(alive.contains("alive"), "the sleeper did not survive the transfer: {alive}");

    // The target reaches the machine over SSH with its key; the source no
    // longer does.
    let (status, body) = call(&target, "POST", "/servers/srv-transfer/validate").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let checks = body["checks"].as_array().unwrap();
    assert_eq!(checks[0]["name"], json!("ssh"));
    assert_eq!(checks[0]["passed"], json!(true), "the target logs in with its key: {body}");
    let (status, body) = call(&source, "POST", "/servers/srv-transfer/validate").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["valid"], json!(false), "the source cannot vouch any more: {body}");
    assert_eq!(body["checks"][0]["passed"], json!(false), "the source ssh check fails: {body}");

    server_task.abort();
    let _ = std::fs::remove_dir_all(&key_dir);
}

#[tokio::test]
async fn cloud_hetzner_provisioning_reaches_ready_on_an_ssh_machine() {
    if skip_without_database().await {
        return;
    }
    if !docker_cli_available() {
        oxploy_test_support::containers::say(
            "SKIP: no docker daemon for the cloud SSH machine, so it did not run",
        );
        return;
    }
    let server_json = json!({
        "id": 42, "name": "p11d-cloud-vm", "status": "running",
        "public_net": {"ipv4": {"ip": "127.0.0.1"}},
        "datacenter": {"location": {"name": "fsn1"}},
        "server_type": {"name": "cx22"}, "image": {"name": "ubuntu-24.04"},
        "created": "2026-01-01T00:00:00+00:00"
    });
    let base = start_fake_cloud(
        vec![
            FakeRoute {
                method: "GET",
                path: "/locations",
                status: 200,
                body: json!({"locations": [{"name": "fsn1", "city": "Falkenstein", "country": "DE"}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/server_types",
                status: 200,
                body: json!({"server_types": [{"name": "cx22", "cores": 2, "memory": 4, "disk": 40, "architecture": {"x86": true}, "locations": [{"location": "fsn1", "available": true, "deprecation": null}]}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/images",
                status: 200,
                body: json!({"images": [{"name": "ubuntu-24.04", "os_flavor": "ubuntu", "os_version": "24.04"}]}),
            },
            FakeRoute {
                method: "GET",
                path: "/servers",
                status: 200,
                body: json!({"servers": [server_json.clone()]}),
            },
            FakeRoute {
                method: "GET",
                path: "/ssh_keys",
                status: 200,
                body: json!({"ssh_keys": [{"id": 7, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3test"}]}),
            },
            FakeRoute {
                method: "POST",
                path: "/ssh_keys",
                status: 201,
                body: json!({"ssh_key": {"id": 7, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3test"}}),
            },
            FakeRoute {
                method: "POST",
                path: "/servers",
                status: 201,
                body: json!({"server": server_json.clone()}),
            },
            FakeRoute {
                method: "GET",
                path: "/servers/42",
                status: 200,
                body: json!({"server": server_json.clone()}),
            },
        ],
        "/servers/42",
        json!({"server": server_json}),
    );
    if std::env::var("P11D_CLOUD_READY_CHILD").as_deref() == Ok("1") {
        p11d_cloud_ready_body().await;
        return;
    }
    let base_dir = std::env::temp_dir()
        .join(format!("p11d-cloud-{}-{}", std::process::id(), unique_docker_name("base")))
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(&base_dir).unwrap();
    p11d_run_child(
        "cloud_hetzner_provisioning_reaches_ready_on_an_ssh_machine",
        &[
            ("P11D_CLOUD_READY_CHILD", "1"),
            ("OXPLOY_HETZNER_API_BASE", &base),
            ("OXPLOY_DATA_DIR", &base_dir),
            ("OXPLOY_DATA_KEY", P11C_DATA_KEY),
        ],
        2100,
    );
    let _ = std::fs::remove_dir_all(&base_dir);
}

async fn p11d_cloud_ready_body() {
    use sea_orm::EntityTrait;
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(
            |_| {
                tracing_subscriber::EnvFilter::new(
                    "warn,oxploy_api=info,oxploy_infra=info,oxploy_jobs=info",
                )
            },
        ))
        .try_init();
    let data_dir = std::env::var("OXPLOY_DATA_DIR").unwrap();
    let (mut state, org) = cloud_child_state().await;
    state.config = std::sync::Arc::new(oxploy_api::state::AppConfig {
        data_dir: data_dir.clone(),
        ..Default::default()
    });
    let (key_dir, private_pem, public_line) = p11d_make_keypair();
    let machine = P11dSshMachine::start(public_line.trim(), true);
    oxploy_test_support::containers::say(&format!(
        "p11d-cloud: SSH machine {} up on port {}",
        machine.name, machine.port
    ));
    {
        use sea_orm::ActiveModelTrait;
        oxploy_infra::db::entities::ssh_key::ActiveModel {
            ssh_key_id: Set("p11d-ready-key".to_string()),
            private_key: Set(private_pem),
            public_key: Set(public_line.trim().to_owned()),
            name: Set("p11d-ready-key".to_string()),
            description: Set(None),
            created_at: Set(chrono::Utc::now().naive_utc().to_string()),
            last_used_at: Set(None),
            organization_id: Set(org.clone()),
        }
        .insert(&state.db)
        .await
        .unwrap();
    }
    let token_id = store_cloud_token(&state, &org, "hetzner", "p11d-ready").await;
    oxploy_test_support::containers::say("p11d-cloud: token stored");
    let (status, body) = call_json(
        &state,
        "POST",
        "/cloud-providers/servers",
        json!({
            "name": "p11d-cloud-vm",
            "token_id": token_id,
            "region": "fsn1",
            "size": "cx22",
            "image": "ubuntu-24.04",
            "ssh_key_id": "p11d-ready-key",
            "organization_id": org,
            "port": i32::from(machine.port),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_str().unwrap().to_owned();
    let server_id = body["server"]["server_id"]
        .as_str()
        .or_else(|| body["server"]["id"].as_str())
        .unwrap_or_else(|| panic!("the 202 answer must carry the server: {body}"))
        .to_owned();
    let job = oxploy_jobs::cloud_provision::CloudProvisionJob {
        server_id: server_id.clone(),
        data_dir: data_dir.clone(),
    };
    oxploy_test_support::containers::say("p11d-cloud: running the provision job");
    let outcome = match tokio::time::timeout(
        std::time::Duration::from_mins(25),
        oxploy_jobs::cloud_provision::run(&state.db, &job_id, &job),
    )
    .await
    {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => {
            if let Ok(log) =
                oxploy_jobs::server_patching::JobLog::new(&data_dir, Some(&server_id), &job_id)
            {
                let text = std::fs::read_to_string(log.path()).unwrap_or_default();
                oxploy_test_support::containers::say(&format!("p11d-cloud: job log:\n{text}"));
            }
            panic!("the cloud provision job failed: {error}");
        }
        Err(elapsed) => {
            if let Ok(log) =
                oxploy_jobs::server_patching::JobLog::new(&data_dir, Some(&server_id), &job_id)
            {
                let text = std::fs::read_to_string(log.path()).unwrap_or_default();
                oxploy_test_support::containers::say(&format!(
                    "p11d-cloud: job log at timeout:\n{text}"
                ));
            }
            panic!("the cloud provision job timed out: {elapsed}");
        }
    };
    oxploy_test_support::containers::say("p11d-cloud: provision job finished");
    assert_eq!(outcome.cloud_server_id, "42");
    assert_eq!(outcome.ip_address, "127.0.0.1");
    let row = oxploy_infra::db::entities::server::Entity::find_by_id(server_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.cloud_provision_status.as_deref(), Some("ready"), "the row stands ready");
    assert_eq!(row.cloud_provider_server_id.as_deref(), Some("42"));
    // The provisioned machine answers validate's SSH and Docker checks
    // through the panel, over SSH to the machine.
    let (status, body) = call(&state, "POST", &format!("/servers/{server_id}/validate")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let checks = body["checks"].as_array().unwrap();
    let passed = |name: &str| {
        checks
            .iter()
            .find(|check| check["name"] == json!(name))
            .and_then(|check| check["passed"].as_bool())
            .unwrap_or(false)
    };
    assert!(passed("ssh"), "validate ssh passes on the ready machine: {body}");
    assert!(passed("docker_version"), "validate docker passes on the ready machine: {body}");
    let _ = std::fs::remove_dir_all(&key_dir);
}
