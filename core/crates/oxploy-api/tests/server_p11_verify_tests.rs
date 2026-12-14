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
        json!({"name": "org", "owner_id": "test-admin-user-id"}),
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
        "GET {uri} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: __Host-oxploy_session={AUTH_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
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
