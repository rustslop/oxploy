#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

const TOKEN: &str = "server-tools-session";

type Asked = Arc<Mutex<Vec<String>>>;

async fn daemon(state: &mut AppState) -> Asked {
    let asked = Asked::default();
    let seen = asked.clone();
    let answer = move |method: axum::http::Method, uri: axum::http::Uri| {
        let seen = seen.clone();
        async move {
            seen.lock().unwrap().push(format!("{method} {}", uri.path()));
            if uri.path().ends_with("/events") {
                let events = [
                    "exec_create: curl",
                    "exec_start: curl",
                    "health_status: healthy",
                    "start",
                    "die",
                ];
                return events
                    .map(|action| json!({"Type": "container", "Action": action}).to_string())
                    .join("\n")
                    + "\n";
            }
            "{}".to_owned()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = axum::Router::new().fallback(answer);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    state.set_local_docker(
        oxploy_infra::docker::DockerClient::connect_http(&addr.to_string()).unwrap(),
    );
    asked
}

struct Setup {
    state: AppState,
    asked: Asked,
    org: String,
}

async fn setup() -> Setup {
    let db = create_test_db_core().await;
    let admin = ulid::Ulid::new().to_string();
    add_user(&db, &admin, "tools@test.com", "admin").await;
    add_session(&db, &admin, TOKEN).await;
    let org = oxploy_infra::db::services::core::create_organization(&db, "Tools".to_owned(), admin)
        .await
        .unwrap()
        .id;
    let mut state = AppState::new_test(db);
    state.encryption_key = None;
    let asked = daemon(&mut state).await;
    Setup { state, asked, org }
}

async fn project(setup: &Setup) -> String {
    let project = expect(
        &setup.state,
        "POST",
        "/projects",
        TOKEN,
        Some(&format!(r#"{{"name":"Tools","organization_id":"{}"}}"#, setup.org)),
        StatusCode::OK,
    )
    .await;
    project["projectId"]
        .as_str()
        .or_else(|| project["project_id"].as_str())
        .or_else(|| project["id"].as_str())
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn health_check_events_are_left_out_before_the_limit() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let actions = |body: &Value| -> Vec<String> {
        body["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["Action"].as_str().unwrap().to_owned())
            .collect()
    };

    let body =
        expect(&setup.state, "GET", "/docker/events?limit=2", TOKEN, None, StatusCode::OK).await;
    assert_eq!(actions(&body), ["start", "die"]);

    let body = expect(
        &setup.state,
        "GET",
        "/docker/events?limit=2&hide_health_checks=false",
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(actions(&body), ["exec_create: curl", "exec_start: curl"]);
}

#[tokio::test]
async fn a_cleanup_that_deletes_volumes_needs_confirm() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    for route in ["clean-unused-volumes", "clean-docker-prune", "clean-all"] {
        let (status, body) =
            call(&setup.state, "POST", &format!("/settings/{route}"), Some(TOKEN), None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{route}: {body}");
    }
    assert!(setup.asked.lock().unwrap().is_empty());

    expect(
        &setup.state,
        "POST",
        "/settings/clean-unused-volumes?confirm=true",
        TOKEN,
        None,
        StatusCode::OK,
    )
    .await;
    assert!(setup.asked.lock().unwrap().iter().any(|asked| asked.ends_with("/volumes/prune")));
}

#[tokio::test]
async fn the_log_cleanup_schedule_is_checked_and_empties_the_access_log() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let save = |cron: &str| json!({"cron_expression": cron}).to_string();

    let body =
        expect(&setup.state, "GET", "/settings/log-cleanup", TOKEN, None, StatusCode::OK).await;
    assert_eq!(body["active"], false, "{body}");
    let (status, body) =
        call(&setup.state, "POST", "/settings/log-cleanup", Some(TOKEN), Some(&save("nightly")))
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let data = tempfile::tempdir().unwrap();
    let data_dir = data.path().to_str().unwrap();
    let log = oxploy_jobs::traffic::access_log_path(data_dir);
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "a request\n").unwrap();
    let collector = oxploy_jobs::traffic::TrafficCollector::new();
    let at = "2026-03-01T03:00:30Z".parse().unwrap();
    let tick = || oxploy_jobs::log_cleanup::tick(&setup.state.db, &collector, data_dir, at);

    tick().await;
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 10);

    expect(
        &setup.state,
        "POST",
        "/settings/log-cleanup",
        TOKEN,
        Some(&save("0 3 * * *")),
        StatusCode::OK,
    )
    .await;
    let body =
        expect(&setup.state, "GET", "/settings/log-cleanup", TOKEN, None, StatusCode::OK).await;
    assert_eq!(body["active"], true, "{body}");
    tick().await;
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
}

#[tokio::test]
async fn a_click_redirects_only_to_a_link_of_the_message() {
    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let project = project(&setup).await;
    let now = time::OffsetDateTime::now_utc();
    oxploy_infra::db::entities::app_email_message::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(project),
        to_email: Set("to@test.com".to_owned()),
        from_email: Set("from@test.com".to_owned()),
        subject: Set("Hello".to_owned()),
        body_html: Set(r#"<a href="https://example.com/a?x=1&amp;y=2">go</a>"#.to_owned()),
        body_text: Set("See https://example.com/docs.".to_owned()),
        status: Set("sent".to_owned()),
        provider_message_id: Set(None),
        tracking_enabled: Set(true),
        tracking_token: Set("click-token".to_owned()),
        error: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&setup.state.db)
    .await
    .unwrap();

    let click = |token: &str, url: &str| {
        let query: String = url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
        format!("/app-services/v1/track/click/{token}?url={query}")
    };
    for url in ["https://example.com/a?x=1&y=2", "https://example.com/docs"] {
        let (status, body) =
            call(&setup.state, "GET", &click("click-token", url), None, None).await;
        assert_eq!(status, StatusCode::FOUND, "{url}: {body}");
    }
    for (token, url) in [
        ("click-token", "https://evil.example/"),
        ("click-token", "https://example.com/a"),
        ("wrong-token", "https://example.com/docs"),
    ] {
        let (status, body) = call(&setup.state, "GET", &click(token, url), None, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{token} {url}: {body}");
    }
}

#[tokio::test]
async fn service_urls_follow_an_edited_domain() {
    use oxploy_infra::db::entities::{compose, domain};

    if skip_without_database().await {
        return;
    }
    let setup = setup().await;
    let project = project(&setup).await;
    let file =
        "services:\n  web:\n    image: nginx\n    environment:\n      - SERVICE_URL_APP_3000\n";
    let created = expect(
        &setup.state,
        "POST",
        "/compose",
        TOKEN,
        Some(&json!({"name": "magic", "project_id": project, "compose_content": file}).to_string()),
        StatusCode::OK,
    )
    .await;
    let id = created["id"].as_str().unwrap().to_owned();
    let deploy = async || {
        let (status, body) =
            call(&setup.state, "POST", &format!("/compose/{id}/deploy"), Some(TOKEN), None).await;
        assert!(status.is_success(), "{status}: {body}");
        compose::Entity::find_by_id(id.clone())
            .one(&setup.state.db)
            .await
            .unwrap()
            .unwrap()
            .env
            .unwrap()
    };
    let domains = async || {
        domain::Entity::find()
            .filter(domain::Column::ComposeId.eq(id.clone()))
            .all(&setup.state.db)
            .await
            .unwrap()
    };

    let env = deploy().await;
    assert!(env.contains("SERVICE_URL_APP=http://"), "{env}");

    let mut edited: domain::ActiveModel = domains().await.remove(0).into();
    edited.host = Set("app.example.com".to_owned());
    edited.https = Set(true);
    edited.update(&setup.state.db).await.unwrap();

    let env = deploy().await;
    for line in [
        "SERVICE_URL_APP=https://app.example.com",
        "SERVICE_FQDN_APP=app.example.com",
        "SERVICE_URL_APP_3000=https://app.example.com:3000",
        "SERVICE_FQDN_APP_3000=app.example.com:3000",
    ] {
        assert!(env.lines().any(|kept| kept == line), "{line} in {env}");
    }
    assert_eq!(env.matches("SERVICE_URL_APP=").count(), 1, "{env}");
    assert_eq!(domains().await.len(), 1);
}
