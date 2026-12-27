#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::tenants::{Estate, tenants};
use common::*;
use sea_orm::EntityTrait;

async fn key(state: &AppState, owner: &str, limit: Value) -> String {
    let mut body = json!({ "name": "limited", "scopes": ["root"] });
    body.as_object_mut().unwrap().extend(limit.as_object().unwrap().clone());
    let made =
        expect(state, "POST", "/api-keys", owner, Some(&body.to_string()), StatusCode::OK).await;
    format!("Bearer {}", made["key"].as_str().unwrap())
}

fn by_id(e: &Estate) -> Vec<String> {
    let mut paths = vec![
        format!("/projects/{}", e.project),
        format!("/environments/{}", e.environment),
        format!("/applications/{}", e.application),
        format!("/compose/{}", e.compose),
        format!("/clickhouse/{}", e.clickhouse),
        format!("/domains/{}", e.domain),
        format!("/mounts/{}", e.mount),
        format!("/ports/{}", e.port),
        format!("/redirects/{}", e.redirect),
        format!("/security/{}", e.security),
        format!("/backups/{}", e.backup),
        format!("/volume-backups/{}", e.volume_backup),
        format!("/schedules/{}", e.schedule),
        format!("/preview-deployments/{}", e.preview),
        format!("/patches/{}", e.patch),
    ];
    paths.extend(e.databases().iter().map(|(engine, id)| format!("/{engine}/{id}")));
    paths
}

const LISTS: &[&str] = &[
    "/projects",
    "/applications",
    "/compose",
    "/postgres",
    "/mysql",
    "/mariadb",
    "/mongo",
    "/redis",
    "/libsql",
    "/clickhouse",
    "/deployments",
    "/deployments/centralized",
    "/resources",
    "/search?q=alpha",
    "/projects/search?q=alpha",
    "/environments/search?q=alpha",
    "/applications/search?q=alpha",
    "/compose/search?q=alpha",
    "/domains",
    "/backups",
    "/volume-backups",
    "/schedules",
    "/mounts",
    "/ports",
    "/redirects",
    "/security",
    "/rollbacks",
    "/preview-deployments",
    "/patches",
    "/overview/services",
    "/overview/domains",
    "/overview/backups",
];

const CLOSED: &[&str] = &[
    "/servers",
    "/destinations",
    "/organizations",
    "/api-keys",
    "/notifications",
    "/registries",
    "/ssh-keys",
    "/certificates",
    "/audit-logs",
    "/users",
    "/settings",
];

#[tokio::test]
async fn a_limited_key_can_be_saved_after_its_project_is_gone() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let (state, a) = (&t.state, &t.a);
    let org = a.org.clone();
    let other = oxploy_infra::db::services::core::create_project(&state.db, "short".into(), org)
        .await
        .unwrap()
        .project_id;
    let made = json!({ "name": "k", "scopes": ["root"], "project_ids": [a.project, other] });
    let made =
        expect(state, "POST", "/api-keys", &a.token, Some(&made.to_string()), StatusCode::OK).await;
    let uri = format!("/api-keys/{}", made["id"].as_str().unwrap());
    let save = async |projects: Value| {
        let body = json!({ "name": "renamed", "project_ids": projects, "service_ids": [] });
        call(state, "PATCH", &uri, Some(&a.token), Some(&body.to_string())).await
    };
    oxploy_infra::db::entities::project::Entity::delete_by_id(&other)
        .exec(&state.db)
        .await
        .unwrap();

    let (status, value) = save(json!([a.project, other])).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["project_ids"], json!([a.project]), "{value}");
    let (status, value) = save(json!([a.project, "never-there"])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{value}");

    oxploy_infra::db::entities::environment::Entity::delete_many().exec(&state.db).await.unwrap();
    oxploy_infra::db::entities::project::Entity::delete_by_id(&a.project)
        .exec(&state.db)
        .await
        .unwrap();
    let (status, value) = save(json!([a.project])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a limit never falls away: {value}");
}

#[tokio::test]
async fn a_key_limited_to_one_project_cannot_reach_another() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let (state, a, b) = (&t.state, &t.a, &t.b);
    let other = expect(
        state,
        "POST",
        "/projects",
        &a.token,
        Some(&json!({ "name": "elsewhere", "organization_id": a.org }).to_string()),
        StatusCode::OK,
    )
    .await;
    let other = other["project_id"].as_str().or_else(|| other["id"].as_str()).unwrap().to_owned();
    let outside = key(state, &a.token, json!({ "project_ids": [other] })).await;
    let inside = key(state, &a.token, json!({ "project_ids": [a.project] })).await;

    let mut wrong = Vec::new();
    for path in by_id(a) {
        let (session, _) = call(state, "GET", &path, Some(&a.token), None).await;
        let (allowed, _) = call(state, "GET", &path, Some(&inside), None).await;
        let (refused, body) = call(state, "GET", &path, Some(&outside), None).await;
        if allowed != session {
            wrong.push(format!("inside GET {path}: {allowed}, session {session}"));
        }
        if refused != StatusCode::NOT_FOUND {
            wrong.push(format!("outside GET {path}: {refused} {body}"));
        }
    }
    for path in by_id(b) {
        let (status, _) = call(state, "GET", &path, Some(&inside), None).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("other organization GET {path}: {status}"));
        }
    }
    for path in LISTS {
        let (_, body) = call(state, "GET", path, Some(&outside), None).await;
        let text = body.to_string();
        for marker in a.markers() {
            if marker != a.tag && marker != a.org && text.contains(marker) {
                wrong.push(format!("outside list {path} shows {marker}"));
                break;
            }
        }
    }
    for path in CLOSED {
        let (status, _) = call(state, "GET", path, Some(&inside), None).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("closed GET {path}: {status}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let (status, list) = call(state, "GET", "/applications", Some(&inside), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list.to_string().contains(&a.application), "{list}");

    let writes = [
        ("DELETE", format!("/applications/{}", a.application), None),
        ("POST", format!("/applications/{}/deploy", a.application), None),
        ("PATCH", format!("/postgres/{}", a.postgres), Some(json!({ "name": "x" }))),
        ("DELETE", format!("/domains/{}", a.domain), None),
        (
            "POST",
            "/domains".to_owned(),
            Some(json!({ "application_id": a.application, "host": "a.example.com" })),
        ),
        (
            "POST",
            "/applications".to_owned(),
            Some(json!({ "name": "x", "environment_id": a.environment })),
        ),
        ("POST", "/projects".to_owned(), Some(json!({ "name": "x", "organization_id": a.org }))),
        ("DELETE", format!("/projects/{}", a.project), None),
    ];
    for (method, path, body) in writes {
        let body = body.map(|body| body.to_string());
        let (status, value) = call(state, method, &path, Some(&outside), body.as_deref()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {value}");
    }
    expect(
        state,
        "GET",
        &format!("/applications/{}", a.application),
        &a.token,
        None,
        StatusCode::OK,
    )
    .await;
}

#[tokio::test]
async fn a_key_limited_to_one_service_reaches_only_that_service() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let (state, a) = (&t.state, &t.a);
    let limited = key(state, &a.token, json!({ "service_ids": [a.application] })).await;

    for (path, want) in [
        (format!("/applications/{}", a.application), StatusCode::OK),
        (format!("/domains/{}", a.domain), StatusCode::OK),
        (format!("/projects/{}", a.project), StatusCode::OK),
        (format!("/compose/{}", a.compose), StatusCode::NOT_FOUND),
        (format!("/postgres/{}", a.postgres), StatusCode::NOT_FOUND),
    ] {
        expect(state, "GET", &path, &limited, None, want).await;
    }
    let (_, list) = call(state, "GET", "/resources", Some(&limited), None).await;
    assert!(list.to_string().contains(&a.application), "{list}");
    assert!(!list.to_string().contains(&a.postgres), "{list}");
    expect(
        state,
        "POST",
        &format!("/environments/{}/duplicate", a.environment),
        &limited,
        Some("{}"),
        StatusCode::NOT_FOUND,
    )
    .await;
}

#[tokio::test]
async fn a_key_limit_never_exceeds_its_owner() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let (state, a, b) = (&t.state, &t.a, &t.b);
    for limit in [json!({ "project_ids": [b.project] }), json!({ "service_ids": [b.application] })]
    {
        let mut body = json!({ "name": "greedy", "scopes": ["root"] });
        body.as_object_mut().unwrap().extend(limit.as_object().unwrap().clone());
        let (status, value) =
            call(state, "POST", "/api-keys", Some(&a.token), Some(&body.to_string())).await;
        assert!(status.is_client_error(), "{status} {value}");
    }
    let unlimited = key(state, &a.token, json!({})).await;
    let keys = expect(state, "GET", "/api-keys", &unlimited, None, StatusCode::OK).await;
    assert!(keys.to_string().contains("\"project_ids\":null"), "{keys}");
}
