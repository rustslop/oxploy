#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Instance timezone API tests (PLT-019, P16.S03).
//!
//! Proves the two user-visible halves of the feature: the setting is stored
//! and validated through PATCH /settings, and schedule display renders
//! `next_run_at` in the configured timezone (with the zone's UTC offset),
//! not in UTC.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "test-session-token-for-timezone-tests";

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

/// Seed a local-server schedule (no external service target needed) owned by
/// nobody in particular — list rendering must not depend on the target.
async fn insert_schedule(db: &sea_orm::DatabaseConnection, cron: &str) -> String {
    let now = chrono::Utc::now().to_rfc3339();
    let schedule_id = format!("sch-tz-{}", std::process::id());
    let active = oxploy_infra::db::entities::schedule::ActiveModel {
        schedule_id: Set(schedule_id),
        name: Set("tz-test".to_string()),
        description: Set(None),
        cron_expression: Set(cron.to_string()),
        app_name: Set("tz-app".to_string()),
        service_name: Set(None),
        shell_type: Set(oxploy_infra::db::entities::enums::ShellType::Sh),
        schedule_type: Set(oxploy_infra::db::entities::enums::ScheduleType::LocalServer),
        command: Set("true".to_string()),
        script: Set(None),
        application_id: Set(None),
        compose_id: Set(None),
        server_id: Set(None),
        organization_id: Set(None),
        enabled: Set(true),
        timezone: Set(None),
        created_at: Set(now.clone()),
        updated_at: Set(now),
    };
    let model = active.insert(db).await.unwrap();
    model.schedule_id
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

async fn timezone_state() -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db, "tz-admin-user", "admin@timezone.test", "admin").await;
    insert_session(&db, "tz-admin-session", "tz-admin-user", ADMIN_TOKEN).await;
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: "/tmp".into(), ..AppConfig::default() });
    state
}

/// GET /settings reports the instance timezone, defaulting to UTC.
#[tokio::test]
async fn timezone_settings_default_to_utc_and_round_trip() {
    if skip_without_database().await {
        return;
    }
    let state = timezone_state().await;

    let (status, body) = send(&state, "GET", "/settings", None, Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["instance_timezone"], "UTC");

    // PATCH a real IANA name on.
    let (status, body) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({"instance_timezone": "Asia/Tokyo"})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["instance_timezone"], "Asia/Tokyo");

    // The GET now reports it (persisted, not echoed).
    let (_, body) = send(&state, "GET", "/settings", None, Some(ADMIN_TOKEN)).await;
    assert_eq!(body["instance_timezone"], "Asia/Tokyo");
}

/// An invalid timezone name is rejected with a validation error, never
/// stored (cron would silently fall back to UTC otherwise).
#[tokio::test]
async fn timezone_settings_reject_unknown_zone_names() {
    if skip_without_database().await {
        return;
    }
    let state = timezone_state().await;

    let (status, body) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({"instance_timezone": "Solar/Mars"})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");

    // Nothing was stored.
    let (_, body) = send(&state, "GET", "/settings", None, Some(ADMIN_TOKEN)).await;
    assert_eq!(body["instance_timezone"], "UTC");
}

/// Display half of the acceptance: schedule responses carry the instance
/// timezone name and a `next_run_at` rendered in that zone (Tokyo +09:00),
/// computed from the cron expression.
#[tokio::test]
async fn timezone_schedule_next_run_renders_in_instance_timezone() {
    if skip_without_database().await {
        return;
    }
    let state = timezone_state().await;
    let schedule_id = insert_schedule(&state.db, "0 9 * * *").await;

    // UTC first: 09:00 UTC has a +00:00 offset.
    let (status, body) =
        send(&state, "GET", &format!("/schedules/{schedule_id}"), None, Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["timezone"], "UTC");
    assert!(body["next_run_at"].as_str().unwrap().ends_with("+00:00"), "next_run_at: {body}");

    // Switch the instance to Tokyo and re-read: same cron, +09:00 offset.
    let (status, _) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({"instance_timezone": "Asia/Tokyo"})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) =
        send(&state, "GET", &format!("/schedules/{schedule_id}"), None, Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["timezone"], "Asia/Tokyo");
    let next_run = body["next_run_at"].as_str().expect("next_run_at present");
    assert!(next_run.ends_with("+09:00"), "next_run_at: {next_run}");
    assert!(next_run.contains("T09:00:00+09:00"), "09:00 wall clock in Tokyo, got {next_run}");
}

/// The schedule list carries the same fields as the single fetch.
#[tokio::test]
async fn timezone_schedule_list_carries_timezone_fields() {
    if skip_without_database().await {
        return;
    }
    let state = timezone_state().await;
    insert_schedule(&state.db, "*/5 * * * *").await;

    let (status, body) =
        send(&state, "GET", "/schedules?page=1&limit=10", None, Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let items = body["data"].as_array().expect("paginated data");
    assert_eq!(items.len(), 1, "one seeded schedule, got {items:?}");
    for item in items {
        assert_eq!(item["timezone"], "UTC");
        assert!(item["next_run_at"].as_str().is_some(), "item: {item}");
    }
}

/// A timezone PATCH must move the LIVE crons to the new zone in the same
/// request (final audit): the scheduler used to keep firing on the old
/// zone's registration until the 15-minute DST watchdog swept, while
/// schedule responses already rendered `next_run_at` in the new zone —
/// displayed and actual fire times diverged for up to one watchdog
/// interval.
#[tokio::test]
async fn timezone_patch_reregisters_live_crons_immediately() {
    if skip_without_database().await {
        return;
    }
    let mut state = timezone_state().await;
    let schedule_id = insert_schedule(&state.db, "0 9 * * *").await;

    // A live scheduler wired into the state exactly like `oxploy serve`
    // does: the schedule's cron registers under the UTC default at load.
    let scheduler = oxploy_jobs::scheduler::JobScheduler::new(
        state.db.clone(),
        oxploy_infra::docker::DockerClient::connect_without_daemon().unwrap(),
        "/tmp",
    )
    .await
    .unwrap();
    assert_eq!(scheduler.load_from_db().await.unwrap(), 1, "one schedule loads");
    state.scheduler = Some(Arc::new(scheduler));
    assert_eq!(
        state.scheduler.as_ref().unwrap().registered_zone(&schedule_id).await,
        Some(chrono_tz::UTC),
        "fixture: the cron is registered under UTC before the change"
    );

    let (status, body) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({"instance_timezone": "Asia/Tokyo"})),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");

    assert_eq!(
        state.scheduler.as_ref().unwrap().registered_zone(&schedule_id).await,
        Some(chrono_tz::Asia::Tokyo),
        "the live registration must move to the new zone inside the PATCH, not one \
         15-minute watchdog interval later"
    );
}

async fn zone_of(state: &AppState) -> Option<chrono_tz::Tz> {
    state.scheduler.as_ref().unwrap().registered_zone("cleanup:local").await
}

/// P02.S17 (JOB-028): saving the Docker-cleanup flag converges the
/// `cleanup:local` cron in the same request, by both routes that save it.
/// A cleanup turned off must not fire at its next 23:50, and one turned on
/// must be registered before the response returns — not at the next sweep.
#[tokio::test]
async fn cleanup_flag_converges_its_cron_in_the_same_request() {
    if skip_without_database().await {
        return;
    }
    let mut state = timezone_state().await;
    // The settings row, with the cleanup on, as a running panel has it.
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_owned()),
        enable_docker_cleanup: Set(true),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();

    let scheduler = oxploy_jobs::scheduler::JobScheduler::new(
        state.db.clone(),
        oxploy_infra::docker::DockerClient::connect_without_daemon().unwrap(),
        "/tmp",
    )
    .await
    .unwrap();
    assert_eq!(scheduler.register_cleanup_crons().await.unwrap(), 1, "one cleanup cron registers");
    state.scheduler = Some(Arc::new(scheduler));
    assert_eq!(zone_of(&state).await, Some(chrono_tz::UTC), "fixture: the cleanup cron is live");

    // POST /settings/update-docker-cleanup with false retires it at once.
    let (status, body) = send(
        &state,
        "POST",
        "/settings/update-docker-cleanup",
        Some(json!({ "enabled": false })),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(zone_of(&state).await, None, "turned off: no cleanup cron is tracked");

    // PATCH /settings with true registers it again at once.
    let (status, body) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({ "enable_docker_cleanup": true })),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(zone_of(&state).await, Some(chrono_tz::UTC), "turned on: the cron is registered");

    // And PATCH /settings with false retires it at once.
    let (status, body) = send(
        &state,
        "PATCH",
        "/settings",
        Some(json!({ "enable_docker_cleanup": false })),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(zone_of(&state).await, None, "turned off by PATCH: no cleanup cron is tracked");
}

const TRAFFIC_NONE_ADMIN_TOKEN: &str = "test-session-token-for-traffic-none-tests";

/// A panel whose local host routes through `none`, with the traffic
/// analytics of that host on and one trusted proxy named: the state a
/// server that switched to `none` with its analytics on is in, having
/// never had a Traefik of its own (P12.S22).
async fn traffic_none_state() -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db, "traffic-none-admin", "admin@traffic-none.test", "admin").await;
    insert_session(&db, "traffic-none-session", "traffic-none-admin", TRAFFIC_NONE_ADMIN_TOKEN)
        .await;
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_string()),
        proxy_type: Set("none".to_string()),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    oxploy_infra::db::entities::server_traffic::ActiveModel {
        server_id: Set("local".to_string()),
        enabled: Set(true),
        ip_mode: Set("hashed".to_string()),
        trusted_proxies: Set(json!(["10.0.0.1"])),
        log_offset: Set(0),
        access_log_added: Set(false),
        request_log_on: Set(false),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: "/tmp".into(), ..AppConfig::default() });
    state
}

/// Acceptance: on a server that routes through `none` and never had
/// Traefik, turning the analytics off answers 200 with `enabled` false,
/// and a `PUT` carrying an IP mode and an emptied list of trusted
/// proxies saves both there.
#[tokio::test]
async fn traffic_none_turns_off_without_a_traefik_config() {
    if skip_without_database().await {
        return;
    }
    let state = traffic_none_state().await;
    let token = Some(TRAFFIC_NONE_ADMIN_TOKEN);

    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": false, "ip_mode": "full", "trusted_proxies": [] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["ip_mode"], "full");
    assert_eq!(body["trusted_proxies"], json!([]));
    assert_eq!(body["proxy_type"], "none");
    assert!(body["proxy_restarted"].is_null(), "body: {body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("routes through none"), "message: {message}");

    // What was saved is what a GET answers, not what the PUT echoed.
    let (status, body) = send(&state, "GET", "/servers/local/traffic", None, token).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["ip_mode"], "full");
    assert_eq!(body["trusted_proxies"], json!([]));

    // Turning them on there stays refused, as naming a proxy to trust is.
    let (status, body) =
        send(&state, "PUT", "/servers/local/traffic", Some(json!({ "enabled": true })), token)
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": false, "trusted_proxies": ["10.0.0.9"] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
}

// ── Failed Traefik starts (P12.S20, P12.S25, P12.S26) ─────────────────
//
// The e2e harness cannot make a real daemon refuse a Traefik restart
// with a non-404 error, so these stand in a daemon that answers the
// restart as told (500, then 204) and put the warning logic of
// `PUT /servers/local/traffic` under it on a real Postgres, with the
// panel's own files the only other thing the PUT touches.

use std::collections::VecDeque;
use std::sync::Mutex;

use axum::response::IntoResponse;

const TRAFFIC_RESTART_TOKEN: &str = "test-session-token-for-traffic-restart-tests";

/// A daemon that answers container restarts from a queue of status
/// codes, the last repeating, and remembers what it was asked.
#[derive(Default)]
struct RestartDaemon {
    replies: Mutex<VecDeque<u16>>,
    asked: Mutex<Vec<String>>,
}

impl RestartDaemon {
    fn new(replies: &[u16]) -> Self {
        Self {
            replies: Mutex::new(replies.iter().copied().collect()),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn set(&self, replies: &[u16]) {
        *self.replies.lock().unwrap() = replies.iter().copied().collect();
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn next_code(&self) -> u16 {
        let mut line = self.replies.lock().unwrap();
        if line.len() > 1 {
            line.pop_front().unwrap()
        } else {
            line.front().copied().unwrap_or(204)
        }
    }
}

async fn restart_answer(
    axum::extract::State(daemon): axum::extract::State<Arc<RestartDaemon>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    let asked = uri.path_and_query().map_or("", |part| part.as_str()).to_owned();
    daemon.asked.lock().unwrap().push(format!("POST {asked}"));
    match daemon.next_code() {
        204 => StatusCode::NO_CONTENT.into_response(),
        code => (
            StatusCode::from_u16(code).unwrap(),
            axum::Json(json!({ "message": "port is already allocated" })),
        )
            .into_response(),
    }
}

async fn restart_other(
    axum::extract::State(daemon): axum::extract::State<Arc<RestartDaemon>>,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> axum::response::Response {
    let part = uri.path_and_query().map_or("", |part| part.as_str()).to_owned();
    daemon.asked.lock().unwrap().push(format!("{} {part}", method.as_str().to_uppercase()));
    StatusCode::NOT_FOUND.into_response()
}

/// Stand the restart daemon on a local port and return its client.
async fn stand_in_restarts(
    daemon: RestartDaemon,
) -> (oxploy_infra::docker::DockerClient, Arc<RestartDaemon>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let daemon = Arc::new(daemon);
    let router = axum::Router::new()
        .route("/containers/{name}/restart", axum::routing::post(restart_answer))
        .fallback(restart_other)
        .with_state(daemon.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = oxploy_infra::docker::DockerClient::connect_http(&addr.to_string()).unwrap();
    (client, daemon)
}

/// A panel whose local host routes through Traefik with analytics off,
/// its `traefik.yml` seeded in a test data dir, and the stand-in daemon
/// as its local Docker client. Returns the state and the data dir.
async fn traffic_traefik_state(
    tag: &str,
    docker: oxploy_infra::docker::DockerClient,
) -> (AppState, std::path::PathBuf) {
    let db = create_test_db_core().await;
    insert_user(
        &db,
        &format!("traffic-restart-{tag}"),
        &format!("traffic-restart-{tag}.test"),
        "admin",
    )
    .await;
    insert_session(
        &db,
        &format!("traffic-restart-session-{tag}"),
        &format!("traffic-restart-{tag}"),
        TRAFFIC_RESTART_TOKEN,
    )
    .await;
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_string()),
        proxy_type: Set("traefik".to_string()),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    oxploy_infra::db::entities::server_traffic::ActiveModel {
        server_id: Set("local".to_string()),
        enabled: Set(false),
        ip_mode: Set("hashed".to_string()),
        trusted_proxies: Set(json!([])),
        log_offset: Set(0),
        access_log_added: Set(false),
        request_log_on: Set(false),
        ..Default::default()
    }
    .insert(&db)
    .await
    .unwrap();
    let data_dir =
        std::env::temp_dir().join(format!("oxploy-traffic-restart-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data_dir);
    std::fs::create_dir_all(data_dir.join("traefik")).unwrap();
    std::fs::write(
        data_dir.join("traefik/traefik.yml"),
        "entryPoints:\n  web:\n    address: \":80\"\n",
    )
    .unwrap();
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig {
        data_dir: data_dir.to_string_lossy().into_owned(),
        ..AppConfig::default()
    });
    state.set_local_docker(docker);
    (state, data_dir)
}

fn traefik_yml(data_dir: &std::path::Path) -> String {
    std::fs::read_to_string(data_dir.join("traefik/traefik.yml")).unwrap_or_default()
}

/// P12.S20 and the both-fail half of P12.S26: a PUT that turns the
/// access log on and names proxies, whose Traefik starts both fail
/// with a daemon error, answers `proxy_restarted` false and a warning
/// holding both failures: the access log's, and the trusted proxies'
/// saved for when Traefik next starts.
#[tokio::test]
async fn traffic_both_failed_starts_warn_of_both() {
    if skip_without_database().await {
        return;
    }
    let (docker, daemon) = stand_in_restarts(RestartDaemon::new(&[500])).await;
    let (state, data_dir) = traffic_traefik_state("both", docker).await;
    let token = Some(TRAFFIC_RESTART_TOKEN);

    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": true, "trusted_proxies": ["10.55.0.1"] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["proxy_restarted"], false, "body: {body}");
    let warning = body["warning"].as_str().unwrap_or_default();
    assert!(
        warning.contains("the configuration is saved, but the proxy could not be started again"),
        "warning: {warning}"
    );
    assert!(warning.contains("the trusted proxies are saved"), "warning: {warning}");
    assert!(
        warning.contains("takes X-Forwarded-For from them when it next starts"),
        "warning: {warning}"
    );
    assert_eq!(daemon.asked().len(), 2, "asked: {:?}", daemon.asked());
    let config = traefik_yml(&data_dir);
    assert!(config.contains("accessLog"), "config: {config}");
    assert!(config.contains("10.55.0.1"), "config: {config}");
    let _ = std::fs::remove_dir_all(&data_dir);
}

/// P12.S26: where the start after the trusted proxies succeeds, the
/// warning of the failed start after the access log is not left: the
/// PUT answers `proxy_restarted` true and no warning.
#[tokio::test]
async fn traffic_a_failed_start_then_a_successful_one_warns_nothing() {
    if skip_without_database().await {
        return;
    }
    let (docker, daemon) = stand_in_restarts(RestartDaemon::new(&[500, 204])).await;
    let (state, data_dir) = traffic_traefik_state("recover", docker).await;
    let token = Some(TRAFFIC_RESTART_TOKEN);

    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": true, "trusted_proxies": ["10.55.0.1"] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["proxy_restarted"], true, "body: {body}");
    assert!(body["warning"].is_null(), "body: {body}");
    assert_eq!(daemon.asked().len(), 2, "asked: {:?}", daemon.asked());
    let _ = std::fs::remove_dir_all(&data_dir);
}

/// P12.S25: where an emptied list was taken out of `traefik.yml` and
/// the start fails, the warning says Traefik keeps taking
/// `X-Forwarded-For` from those named before until it starts again;
/// where the list is not empty it says Traefik takes them from it
/// when it next starts.
#[tokio::test]
async fn traffic_emptied_list_failed_start_says_who_is_taken_until_then() {
    if skip_without_database().await {
        return;
    }
    let (docker, daemon) = stand_in_restarts(RestartDaemon::new(&[204])).await;
    let (state, data_dir) = traffic_traefik_state("emptied", docker).await;
    let token = Some(TRAFFIC_RESTART_TOKEN);

    // Name a proxy with the daemon answering, so the configuration
    // and the row both name it.
    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "enabled": true, "trusted_proxies": ["10.55.0.1"] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["warning"].is_null(), "body: {body}");
    assert!(traefik_yml(&data_dir).contains("10.55.0.1"));

    daemon.set(&[500]);
    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "trusted_proxies": [] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["proxy_restarted"], false, "body: {body}");
    let warning = body["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("no proxy is trusted now"), "warning: {warning}");
    assert!(
        warning
            .contains("keeps taking X-Forwarded-For from those named before until it starts again"),
        "warning: {warning}"
    );
    assert!(!traefik_yml(&data_dir).contains("10.55.0.1"), "config: {}", traefik_yml(&data_dir));

    let (status, body) = send(
        &state,
        "PUT",
        "/servers/local/traffic",
        Some(json!({ "trusted_proxies": ["10.55.0.2"] })),
        token,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["proxy_restarted"], false, "body: {body}");
    let warning = body["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("the trusted proxies are saved"), "warning: {warning}");
    assert!(
        warning.contains("takes X-Forwarded-For from them when it next starts"),
        "warning: {warning}"
    );
    let _ = std::fs::remove_dir_all(&data_dir);
}
