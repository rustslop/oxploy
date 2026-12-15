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

/// A stand-in for the Hetzner API on a loopback port. Answers from the route
/// table and records every request as `METHOD path body`.
fn start_fake_hetzner(routes: Vec<FakeRoute>) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let routes = std::sync::Arc::new(std::sync::Mutex::new(routes));
    let seen_thread = std::sync::Arc::clone(&seen);
    let routes_thread = std::sync::Arc::clone(&routes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let routes = std::sync::Arc::clone(&routes_thread);
            let seen = std::sync::Arc::clone(&seen_thread);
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
                let bare_path = path.split('?').next().unwrap_or(path);
                // Control paths for the cloud test, which runs in a child
                // process: they are not provider calls and are not recorded.
                let (status_code, payload) = if bare_path == "/__seen" {
                    (200, seen.lock().unwrap().join("\n"))
                } else if bare_path == "/__set_off" {
                    {
                        let mut table = routes.lock().unwrap();
                        for route in table.iter_mut() {
                            if route.method == "GET" && route.path == "/servers/42" {
                                route.body["server"]["status"] = json!("off");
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
    let base = start_fake_hetzner(vec![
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
    ]);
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
    oxploy_jobs::cloud_provision::status_pass(&state.db).await;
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
