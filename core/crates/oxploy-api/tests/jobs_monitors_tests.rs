#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Monitors, health, outbound URL checks and managed databases over the HTTP surface, against
//! real Postgres and with no Docker daemon.

mod common;

use common::*;
use oxploy_infra::db::entities::{job, uptime_check, uptime_monitor};
use oxploy_infra::docker::DockerClient;
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};

async fn without_docker() -> Cast {
    let mut cast = cast().await;
    cast.state.set_local_docker(DockerClient::connect_without_daemon().unwrap());
    cast
}

async fn send(cast: &Cast, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let body = body.map(|body| body.to_string());
    call(&cast.state, method, uri, Some("platform-token"), body.as_deref()).await
}

async fn ok(cast: &Cast, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, value) = send(cast, method, uri, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {value}");
    value
}

async fn observability(cast: &Cast) -> String {
    let base = format!("/projects/{}/observability", cast.p1);
    ok(cast, "PUT", &base, Some(json!({ "enabled": true }))).await;
    base
}

async fn uptime_alarms(cast: &Cast, base: &str) -> usize {
    let alarms = ok(cast, "GET", &format!("{base}/alarms"), None).await;
    alarms["alarms"].as_array().unwrap().iter().filter(|a| a["kind"] == "uptime").count()
}

#[tokio::test]
async fn an_outage_opens_only_after_the_threshold_of_failures() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let base = observability(&cast).await;
    for threshold in [0, 11] {
        let body =
            json!({"name": "shop", "url": "http://127.0.0.1:9/", "failure_threshold": threshold});
        let (status, body) = send(&cast, "POST", &format!("{base}/monitors"), Some(body)).await;
        assert!(status.is_client_error(), "{threshold}: {status} {body}");
    }
    let monitor = ok(
        &cast,
        "POST",
        &format!("{base}/monitors"),
        Some(json!({"name": "shop", "url": "http://127.0.0.1:9/", "failure_threshold": 3})),
    )
    .await;
    assert_eq!(monitor["failure_threshold"], 3);
    let check = format!("{base}/monitors/{}/check", monitor["id"].as_str().unwrap());
    for _ in 0..2 {
        ok(&cast, "POST", &check, None).await;
    }
    assert_eq!(uptime_alarms(&cast, &base).await, 0);
    ok(&cast, "POST", &check, None).await;
    assert_eq!(uptime_alarms(&cast, &base).await, 1);
}

#[tokio::test]
async fn a_cron_monitor_raises_the_severity_it_was_given() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let base = observability(&cast).await;
    let uri = format!("{base}/cron-monitors");
    let cron = |severity: &str| json!({"name": severity, "slug": severity, "expected_interval_secs": 1, "severity": severity});
    let (status, body) = send(&cast, "POST", &uri, Some(cron("loud"))).await;
    assert!(status.is_client_error(), "{status} {body}");
    ok(&cast, "POST", &uri, Some(cron("error"))).await;
    tokio::time::sleep(std::time::Duration::from_millis(2_100)).await;
    oxploy_jobs::observability::tick(&cast.state.db).await.unwrap();
    let alarms = ok(&cast, "GET", &format!("{base}/alarms"), None).await;
    let alarm = alarms["alarms"].as_array().unwrap().iter().find(|a| a["kind"] == "cron").unwrap();
    assert_eq!(alarm["severity"], "error", "{alarms}");
}

#[tokio::test]
async fn slow_targets_are_checked_side_by_side_and_stamped_when_they_were_due() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let base = observability(&cast).await;
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", silent.local_addr().unwrap().port());
    for name in ["a", "b", "c", "d"] {
        let body = json!({"name": name, "url": url, "timeout_secs": 3});
        ok(&cast, "POST", &format!("{base}/monitors"), Some(body)).await;
    }
    let started = std::time::Instant::now();
    let report = oxploy_jobs::observability::tick(&cast.state.db).await.unwrap();
    assert_eq!(report.checks_run, 4);
    assert!(started.elapsed() < std::time::Duration::from_secs(9), "{:?}", started.elapsed());
    for monitor in uptime_monitor::Entity::find().all(&cast.state.db).await.unwrap() {
        let check = uptime_check::Entity::find()
            .filter(uptime_check::Column::MonitorId.eq(monitor.id.clone()))
            .one(&cast.state.db)
            .await
            .unwrap()
            .unwrap();
        let waited = check.checked_at - monitor.last_checked_at.unwrap();
        assert!(waited > time::Duration::seconds(2), "{waited}");
    }
}

#[tokio::test]
async fn metadata_addresses_are_refused_however_they_are_written() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let base = observability(&cast).await;
    for url in [
        "http://[::ffff:169.254.169.254]/",
        "http://[fd00:ec2::254]/",
        "http://2852039166/",
        "http://metadata.google.internal./",
    ] {
        let body = json!({"name": "m", "url": url});
        let (status, body) = send(&cast, "POST", &format!("{base}/monitors"), Some(body)).await;
        assert!(status.is_client_error(), "{url}: {status} {body}");
        let provider = json!({"name": "p", "api_base_url": url, "api_key": "not-a-real-key"});
        let uri = format!("/projects/{}/ai-gateway/providers", cast.p1);
        let (status, body) = send(&cast, "POST", &uri, Some(provider)).await;
        assert!(status.is_client_error(), "{url}: {status} {body}");
    }
}

#[tokio::test]
async fn health_stays_200_and_names_what_does_not_answer() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let health = ok(&cast, "GET", "/health", None).await;
    assert_eq!(health["status"], "degraded", "{health}");
    let problems = health["problems"].as_array().unwrap();
    assert!(problems.iter().any(|p| p == "Docker does not answer"), "{health}");
    assert!(!problems.iter().any(|p| p == "the database does not answer"), "{health}");
}

#[tokio::test]
async fn a_page_of_nothing_or_far_past_the_end_is_answered() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    for uri in [
        "/automation/procedures?per_page=0",
        "/automation/actions?page=18446744073709551615&per_page=0",
        "/compose/search?page=18446744073709551615",
        "/audit-logs?page=18446744073709551615",
    ] {
        ok(&cast, "GET", uri, None).await;
    }
}

async fn postgres(cast: &Cast) -> String {
    let body = json!({
        "name": "db", "app_name": "db", "environment_id": cast.e1,
        "database_name": "app", "database_user": "app",
        "database_password": "not-a-real-password",
    });
    ok(cast, "POST", "/postgres", Some(body)).await["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn clearing_the_external_port_redeploys() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let id = postgres(&cast).await;
    let uri = format!("/postgres/{id}/save-connection");
    let jobs = || async { job::Entity::find().count(&cast.state.db).await.unwrap() };
    let before = jobs().await;
    ok(&cast, "POST", &uri, Some(json!({}))).await;
    assert_eq!(jobs().await, before, "nothing was published, so nothing changes");
    ok(&cast, "POST", &uri, Some(json!({"external_port": 25432}))).await;
    assert_eq!(jobs().await, before + 1);
    ok(&cast, "POST", &uri, Some(json!({"external_port": null}))).await;
    assert_eq!(jobs().await, before + 2);
}

#[tokio::test]
async fn a_container_that_cannot_be_removed_is_reported_and_the_row_kept() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let id = postgres(&cast).await;
    let (status, body) = send(&cast, "DELETE", &format!("/postgres/{id}"), None).await;
    assert!(status.is_server_error(), "{status} {body}");
    ok(&cast, "GET", &format!("/postgres/{id}"), None).await;
}

#[tokio::test]
async fn a_database_names_the_deployment_whose_log_to_follow() {
    if skip_without_database().await {
        return;
    }
    let cast = without_docker().await;
    let id = postgres(&cast).await;
    let uri = format!("/postgres/{id}");
    assert_eq!(ok(&cast, "GET", &uri, None).await.get("last_deployment_id"), None);
    for _ in 0..2 {
        let (status, queued) = send(&cast, "POST", &format!("{uri}/deploy"), None).await;
        assert!(status.is_success(), "{status} {queued}");
        let shown = ok(&cast, "GET", &uri, None).await;
        assert_eq!(shown["last_deployment_id"], queued["deploymentId"], "{shown} {queued}");
    }
}
