#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use sea_orm::EntityTrait;

const TOKEN: &str = "log-window-session";

#[derive(Default)]
struct Daemon {
    containers: Mutex<Vec<Value>>,
    logs: Mutex<HashMap<String, Vec<(i64, String)>>>,
    asked: Mutex<Vec<String>>,
}

fn frame(secs: i64, line: &str) -> Vec<u8> {
    let at = chrono::DateTime::from_timestamp(secs, 0).unwrap();
    let payload = format!("{} {line}\n", at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true));
    let mut bytes = vec![1, 0, 0, 0];
    bytes.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    bytes.extend(payload.into_bytes());
    bytes
}

async fn daemon_answers(
    axum::extract::State(daemon): axum::extract::State<Arc<Daemon>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    daemon.asked.lock().unwrap().push(uri.to_string());
    let path = uri.path();
    if path.ends_with("/containers/json") {
        return axum::Json(daemon.containers.lock().unwrap().clone()).into_response();
    }
    let Some(id) = path.strip_suffix("/logs").and_then(|path| path.rsplit('/').next()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let query: HashMap<String, String> =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    let lines = daemon.logs.lock().unwrap().get(id).cloned().unwrap_or_default();
    let tail = query.get("tail").and_then(|tail| tail.parse::<usize>().ok()).unwrap_or(lines.len());
    let body: Vec<u8> = lines
        .iter()
        .skip(lines.len().saturating_sub(tail))
        .flat_map(|(secs, line)| frame(*secs, line))
        .collect();
    body.into_response()
}

fn container(id: &str, name: &str, labels: &Value) -> Value {
    json!({"Id": id, "Names": [format!("/{name}")], "State": "running", "Created": 1, "Labels": labels})
}

struct Setup {
    state: AppState,
    daemon: Arc<Daemon>,
    project: String,
}

async fn setup() -> Setup {
    let db = create_test_db_core().await;
    let admin = ulid::Ulid::new().to_string();
    add_user(&db, &admin, "logs@test.com", "admin").await;
    add_session(&db, &admin, TOKEN).await;
    let org = oxploy_infra::db::services::core::create_organization(&db, "Logs".to_owned(), admin)
        .await
        .unwrap()
        .id;
    let mut state = AppState::new_test(db);

    let daemon = Arc::new(Daemon::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = axum::Router::new().fallback(daemon_answers).with_state(daemon.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    state.set_local_docker(
        oxploy_infra::docker::DockerClient::connect_http(&addr.to_string()).unwrap(),
    );

    let project = expect(
        &state,
        "POST",
        "/projects",
        TOKEN,
        Some(&format!(r#"{{"name":"Logs","organization_id":"{org}"}}"#)),
        StatusCode::OK,
    )
    .await;
    let project = project["projectId"]
        .as_str()
        .or_else(|| project["project_id"].as_str())
        .or_else(|| project["id"].as_str())
        .unwrap()
        .to_owned();
    Setup { state, daemon, project }
}

async fn application(setup: &Setup) -> (String, String) {
    let app = expect(
        &setup.state,
        "POST",
        "/applications",
        TOKEN,
        Some(&format!(r#"{{"name":"web","project_id":"{}"}}"#, setup.project)),
        StatusCode::OK,
    )
    .await;
    (app["id"].as_str().unwrap().to_owned(), app["app_name"].as_str().unwrap().to_owned())
}

fn serve(setup: &Setup, app_name: &str, lines: Vec<(i64, String)>) {
    *setup.daemon.containers.lock().unwrap() = vec![
        container(
            "other",
            &format!("{app_name}-admin"),
            &json!({"com.oxploy.app-name": format!("{app_name}-admin")}),
        ),
        container("mine", "something-else", &json!({"com.oxploy.app-name": app_name})),
    ];
    let mut logs = setup.daemon.logs.lock().unwrap();
    logs.insert("other".to_owned(), vec![(1, "another application".to_owned())]);
    logs.insert("mine".to_owned(), lines);
}

fn numbered(count: i64) -> Vec<(i64, String)> {
    (1..=count).map(|n| (n * 10, format!("line {n}"))).collect()
}

#[tokio::test]
async fn application_logs_come_from_the_labelled_container() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let (id, app_name) = application(&setup).await;
    serve(&setup, &app_name, numbered(2));

    let body = expect(
        &setup.state,
        "GET",
        &format!("/applications/{id}/logs"),
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;

    assert_eq!(body["logs"], "line 1\nline 2\n", "{body}");
    assert_eq!(body["containerId"], "mine");
    assert_eq!(body["truncated"], false);
    assert_eq!(body["first_timestamp"], "1970-01-01T00:00:10.000000000Z");
    assert_eq!(body["last_timestamp"], "1970-01-01T00:00:20.000000000Z");
}

#[tokio::test]
async fn a_long_tail_keeps_the_newest_lines() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let (id, app_name) = application(&setup).await;
    serve(&setup, &app_name, numbered(1500));

    let body = expect(
        &setup.state,
        "GET",
        &format!("/applications/{id}/logs?tail=1200"),
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;

    let logs: Vec<&str> = body["logs"].as_str().unwrap().lines().collect();
    assert_eq!(logs.len(), 1200);
    assert_eq!(logs.first(), Some(&"line 301"));
    assert_eq!(logs.last(), Some(&"line 1500"));
    assert_eq!(body["truncated"], true);
}

#[tokio::test]
async fn until_counts_the_tail_back_from_it() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let (id, app_name) = application(&setup).await;
    serve(&setup, &app_name, numbered(20));

    let body = expect(
        &setup.state,
        "GET",
        &format!("/applications/{id}/logs?tail=3&since=50&until=1970-01-01T00:02:00Z"),
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;

    assert_eq!(body["logs"], "line 10\nline 11\nline 12\n", "{body}");
    assert_eq!(body["truncated"], true);

    let (status, body) = call(
        &setup.state,
        "GET",
        &format!("/applications/{id}/logs?since=lately"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[tokio::test]
async fn compose_logs_come_from_the_labelled_container_and_take_a_range() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let compose = expect(
        &setup.state,
        "POST",
        "/compose",
        TOKEN,
        Some(&format!(
            r#"{{"name":"stack","project_id":"{}","compose_content":"services:\n  web:\n    image: nginx\n"}}"#,
            setup.project
        )),
        StatusCode::OK,
    )
    .await;
    let id = compose["id"].as_str().unwrap().to_owned();
    let row = oxploy_infra::db::entities::compose::Entity::find_by_id(id.clone())
        .one(&setup.state.db)
        .await
        .unwrap()
        .unwrap();
    let app_name = row.app_name;
    *setup.daemon.containers.lock().unwrap() = vec![
        container(
            "other",
            &format!("{app_name}-admin-web-1"),
            &json!({"com.docker.compose.project": format!("{app_name}-admin")}),
        ),
        container("mine", "renamed", &json!({"com.docker.compose.project": app_name})),
    ];
    setup.daemon.logs.lock().unwrap().insert("mine".to_owned(), numbered(5));

    let body = expect(
        &setup.state,
        "GET",
        &format!("/compose/{id}/logs?tail=2"),
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;

    assert_eq!(body["logs"], "line 4\nline 5\n", "{body}");
    assert_eq!(body["containerId"], "mine");
    assert_eq!(body["truncated"], true);
}
