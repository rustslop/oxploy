#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use std::sync::Arc;

use common::tenants::{Tenants, tenants};
use common::*;
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};

fn container(id: &str, name: &str, labels: &Value) -> Value {
    json!({
        "Id": id, "Name": format!("/{name}"), "Names": [format!("/{name}")], "State": "running",
        "Created": 1, "Labels": labels, "Config": { "Labels": labels, "Env": [] },
    })
}

async fn answer(
    axum::extract::State(containers): axum::extract::State<Arc<Vec<Value>>>,
    uri: axum::http::Uri,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if uri.path().ends_with("/containers/json") {
        let query: std::collections::HashMap<String, String> =
            url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                .into_owned()
                .collect();
        let wanted: Value = query
            .get("filters")
            .and_then(|filters| serde_json::from_str(filters).ok())
            .unwrap_or_default();
        let found: Vec<&Value> = containers
            .iter()
            .filter(|container| {
                wanted["label"].as_array().is_none_or(|labels| {
                    labels.iter().filter_map(Value::as_str).all(|pair| {
                        let (key, value) = pair.split_once('=').unwrap();
                        container["Labels"][key] == json!(value)
                    })
                })
            })
            .collect();
        return axum::Json(found).into_response();
    }
    let asked = uri.path().strip_suffix("/json").and_then(|path| path.rsplit('/').next());
    let found = containers.iter().find(|container| {
        asked.is_some_and(|asked| {
            container["Id"] == json!(asked) || container["Name"] == json!(format!("/{asked}"))
        })
    });
    found.map_or_else(
        || {
            let missing = json!({ "message": "no such container" });
            (StatusCode::NOT_FOUND, axum::Json(missing)).into_response()
        },
        |container| {
            axum::Json(json!({
                "Id": container["Id"], "Name": container["Name"], "Config": container["Config"],
            }))
            .into_response()
        },
    )
}

async fn host_with(t: &mut Tenants, containers: Vec<Value>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let router = axum::Router::new().fallback(answer).with_state(Arc::new(containers));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    t.state.set_local_docker(oxploy_infra::docker::DockerClient::connect_http(&address).unwrap());
}

async fn application(t: &Tenants, name: &str) {
    oxploy_infra::db::services::core::create_application(
        &t.state.db,
        name.to_owned(),
        name.to_owned(),
        t.b.environment.clone(),
    )
    .await
    .unwrap();
}

async fn names(t: &Tenants, uri: &str, token: &str) -> Vec<String> {
    let value = expect(&t.state, "GET", uri, token, None, StatusCode::OK).await;
    let rows = value["data"].as_array().or_else(|| value.as_array()).unwrap().clone();
    rows.iter().map(|row| row["Names"][0].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn a_service_named_like_a_container_does_not_open_it() {
    if skip_without_database().await {
        return;
    }
    let mut t = tenants().await;
    let stack = json!({
        "com.docker.compose.project": "alpha-tenant-compose",
        "com.docker.compose.project.working_dir":
            "/etc/oxploy/compose/alpha-tenant-compose/code",
    });
    let by_hand = json!({
        "com.docker.compose.project": "bravo-tenant-compose",
        "com.docker.compose.project.working_dir": "/srv/compose/bravo-tenant-compose",
    });
    let database = json!({"com.oxploy.type": "postgres", "com.oxploy.serviceId": t.a.postgres});
    host_with(
        &mut t,
        vec![
            container("aa01", "oxploy-postgres", &json!({})),
            container("aa02", "alpha-tenant-compose-web-1", &stack),
            container("aa03", "bravo-tenant-compose-web-1", &by_hand),
            container("aa04", "my-own-name", &json!({"com.oxploy.app-name": "bravo-tenant-app"})),
            container("aa05", "alpha-tenant-postgres", &database),
        ],
    )
    .await;
    for name in ["oxploy", "alpha-tenant-compose-web", "alpha-tenant", "alpha-tenant-postgres"] {
        application(&t, name).await;
    }

    let bravo = t.b.token.as_str();
    for id in [
        "oxploy-postgres",
        "aa01",
        "alpha-tenant-compose-web-1",
        "aa02",
        "bravo-tenant-compose-web-1",
        "alpha-tenant-postgres",
        "aa05",
    ] {
        for (method, uri) in [
            ("GET", format!("/docker/container/{id}")),
            ("POST", format!("/docker/containers/{id}/stop")),
            ("POST", format!("/docker/containers/{id}/kill")),
        ] {
            let (status, value) = call(&t.state, method, &uri, Some(bravo), None).await;
            assert!(
                status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
                "{method} {uri} answered {status}: {value}"
            );
        }
    }
    let (status, _) =
        call(&t.state, "GET", "/docker/container/no-such-container", Some(bravo), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    expect(&t.state, "GET", "/docker/container/my-own-name", bravo, None, StatusCode::OK).await;

    let alpha = t.a.token.as_str();
    for id in ["aa02", "alpha-tenant-postgres"] {
        let uri = format!("/docker/container/{id}");
        expect(&t.state, "GET", &uri, alpha, None, StatusCode::OK).await;
    }
    let (status, _) = call(&t.state, "GET", "/docker/container/aa04", Some(alpha), None).await;
    assert!(status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND, "{status}");
}

#[tokio::test]
async fn container_lists_show_only_the_callers_own() {
    if skip_without_database().await {
        return;
    }
    let mut t = tenants().await;
    let stack = json!({
        "com.docker.compose.project": "alpha-tenant-compose",
        "com.docker.compose.project.working_dir":
            "/etc/oxploy/compose/alpha-tenant-compose/code",
    });
    host_with(
        &mut t,
        vec![
            container("aa01", "oxploy-postgres", &json!({})),
            container("aa02", "alpha-tenant-compose-web-1", &stack),
            container("aa04", "my-own-name", &json!({"com.oxploy.app-name": "bravo-tenant-app"})),
        ],
    )
    .await;
    application(&t, "a").await;
    let (alpha, bravo) = (t.a.token.as_str(), t.b.token.as_str());

    assert_eq!(names(&t, "/docker/containers", bravo).await, ["/my-own-name"]);
    assert_eq!(names(&t, "/docker/containers", alpha).await, ["/alpha-tenant-compose-web-1"]);
    let part = "/docker/containers/by-app-name?app_name=a";
    assert_eq!(names(&t, part, bravo).await, ["/my-own-name"]);
    assert_eq!(names(&t, part, alpha).await, ["/alpha-tenant-compose-web-1"]);
    let stack = "/docker/containers/stack/alpha-tenant-compose";
    assert_eq!(names(&t, stack, bravo).await, [] as [String; 0]);
    assert_eq!(names(&t, stack, alpha).await, ["/alpha-tenant-compose-web-1"]);
    let label = "/docker/containers/by-app-label?label_key=com.oxploy.app-name&label_value=bravo-tenant-app";
    assert_eq!(names(&t, label, alpha).await, [] as [String; 0]);
    assert_eq!(names(&t, label, bravo).await, ["/my-own-name"]);
}

#[tokio::test]
async fn no_service_takes_the_name_of_a_container_of_the_panel() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let application = json!({ "name": "oxploy", "project_id": t.b.project }).to_string();
    let (status, value) =
        call(&t.state, "POST", "/applications", Some(&t.b.token), Some(&application)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    let database = json!({
        "name": "db", "app_name": "oxploy-postgres", "database_password": "a-long-password",
        "database_name": "app", "database_user": "app", "environment_id": t.b.environment,
    })
    .to_string();
    let (status, value) =
        call(&t.state, "POST", "/postgres", Some(&t.b.token), Some(&database)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{value}");
}

#[tokio::test]
async fn the_overview_counts_every_backup_of_the_caller() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let before = expect(&t.state, "GET", "/overview", &t.a.token, None, StatusCode::OK).await;
    let row = oxploy_infra::db::services::infra::create_backup(
        &t.state.db,
        "alpha-tenant-clickhouse".to_owned(),
        "0 3 * * *".to_owned(),
        "app".to_owned(),
        "clicks".to_owned(),
        t.a.destination.clone(),
        BackupType::Database,
        DatabaseType::Postgres,
    )
    .await
    .unwrap();
    let mut row = row.into_active_model();
    row.engine_database_id = Set(Some(t.a.clickhouse.clone()));
    row.update(&t.state.db).await.unwrap();

    let count = |value: &Value| value["backups"].as_u64().unwrap();
    let after = expect(&t.state, "GET", "/overview", &t.a.token, None, StatusCode::OK).await;
    assert_eq!(count(&after), count(&before) + 1, "{after}");
    let theirs = expect(&t.state, "GET", "/overview", &t.b.token, None, StatusCode::OK).await;
    assert_eq!(count(&theirs), count(&before), "{theirs}");
}
