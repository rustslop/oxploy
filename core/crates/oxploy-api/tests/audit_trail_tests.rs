#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ConnectInfo;
use common::*;
use oxploy_infra::db::entities::{audit_log, enums::NotificationType};
use oxploy_infra::db::services::infra;
use sea_orm::EntityTrait;
use tower::ServiceExt;

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(format!("/api/v1{uri}"))
        .header(header::USER_AGENT, "audit-test/1.0");
    if let Some(token) = token {
        builder = match token.strip_prefix("Bearer ") {
            Some(_) => builder.header(header::AUTHORIZATION, token),
            None => builder.header(header::COOKIE, format!("__Host-oxploy_session={token}")),
        };
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(String::new, |body| body.to_string());
    let mut request = builder.body(Body::from(body)).unwrap();
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([203, 0, 113, 7], 4000))));
    let response = oxploy_api::app(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 10_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn rows(state: &AppState) -> Vec<audit_log::Model> {
    audit_log::Entity::find().all(&state.db).await.unwrap()
}

async fn row(state: &AppState, matches: impl Fn(&audit_log::Model) -> bool) -> audit_log::Model {
    for _ in 0..100 {
        if let Some(found) = rows(state).await.into_iter().find(|row| matches(row)) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no such audit row in {:#?}", rows(state).await);
}

#[tokio::test]
async fn success_denied_and_failed_changes_are_recorded_without_secrets() {
    if skip_without_database().await {
        return;
    }
    let t = tenants::tenants().await;
    let (state, a, b) = (&t.state, &t.a, &t.b);
    let app = format!("/applications/{}", a.application);
    let secret = "s3cr3t-marker-value";

    let (status, value) = send(
        state,
        "PATCH",
        &app,
        Some(&a.token),
        Some(json!({ "name": "renamed", "build_secrets": format!("TOKEN={secret}") })),
    )
    .await;
    assert!(status.is_success(), "{status} {value}");
    let ok = row(state, |r| r.outcome.as_deref() == Some("success")).await;
    assert_eq!(ok.status_code, Some(i32::from(status.as_u16())));
    assert_eq!(ok.ip_address.as_deref(), Some("203.0.113.7"));
    assert_eq!(ok.user_agent.as_deref(), Some("audit-test/1.0"));
    assert_eq!(ok.auth_method.as_deref(), Some("session"));
    let changes = ok.changes.clone().unwrap();
    let name = changes.as_array().unwrap().iter().find(|c| c["field"] == "name").unwrap();
    assert_eq!(name["new"], "renamed", "{changes}");
    assert_eq!(name["old"], format!("{}-app", a.tag), "{changes}");
    assert!(changes.to_string().contains("[redacted]"), "{changes}");

    let (status, _) =
        send(state, "PATCH", &app, Some(&b.token), Some(json!({ "name": "stolen" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let denied = row(state, |r| r.outcome.as_deref() == Some("denied")).await;
    assert_eq!(
        (denied.status_code, denied.user_id.as_deref()),
        (Some(404), Some(b.user_id.as_str()))
    );

    let (status, _) =
        send(state, "PATCH", &app, Some(&a.token), Some(json!({ "no_such_field": secret }))).await;
    assert!(status.is_client_error(), "{status}");
    let failed = row(state, |r| r.outcome.as_deref() == Some("failed")).await;
    assert_eq!(failed.status_code, Some(i32::from(status.as_u16())));

    let made = send(
        state,
        "POST",
        "/api-keys",
        Some(&a.token),
        Some(json!({ "name": "audit-key", "scopes": ["root"] })),
    )
    .await
    .1;
    let key = made["key"].as_str().unwrap();
    send(state, "PATCH", &app, Some(&format!("Bearer {key}")), Some(json!({ "name": "by-key" })))
        .await;
    let by_key = row(state, |r| r.auth_method.as_deref() == Some("api_key")).await;
    assert_eq!(by_key.api_key_name.as_deref(), Some("audit-key"));
    assert_eq!(by_key.api_key_id.as_deref(), made["id"].as_str());

    for row in rows(state).await {
        let text = format!("{row:?}");
        assert!(!text.contains(secret) && !text.contains(key), "{text}");
    }

    let (status, found) = send(
        state,
        "GET",
        "/audit-logs?outcome=denied&ip_address=203.0.113.7",
        Some(&b.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let found = found["data"].as_array().unwrap().clone();
    assert!(!found.is_empty() && found.iter().all(|r| r["outcome"] == "denied"), "{found:?}");
}

#[tokio::test]
async fn a_failed_sign_in_is_recorded() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    add_credentials(&c.state.db, &c.owner1_id, PASSWORD).await;
    let body = json!({ "email": "owner1@p14.test", "password": "wrong password here 1" });
    let (status, _) = send(&c.state, "POST", "/auth/login", None, Some(body)).await;
    assert!(status.is_client_error(), "{status}");
    let tried = row(&c.state, |r| r.action == "auth.login").await;
    assert_eq!(tried.outcome.as_deref(), Some("denied"));
    assert_eq!(tried.user_email, "owner1@p14.test");
    assert_eq!(tried.ip_address.as_deref(), Some("203.0.113.7"));
}

async fn sink() -> (String, Arc<Mutex<Vec<String>>>) {
    let bodies: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = bodies.clone();
    let router = axum::Router::new().route(
        "/notify",
        axum::routing::post(move |body: String| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(body);
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/notify", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, bodies)
}

async fn channel(state: &AppState, org: &str, url: &str) -> String {
    let made = infra::create_notification(
        &state.db,
        "sink".to_owned(),
        NotificationType::Custom,
        org.to_owned(),
    )
    .await
    .unwrap();
    let custom = infra::create_custom_notification(&state.db, url.to_owned(), None).await.unwrap();
    infra::link_notification_channel(
        &state.db,
        &made.notification_id,
        &custom.custom_id,
        NotificationType::Custom,
    )
    .await
    .unwrap()
    .notification_id
}

#[tokio::test]
async fn security_alerts_are_off_by_default_and_rate_limited() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let (url, bodies) = sink().await;
    let id = channel(&c.state, &c.org1, &url).await;
    let create = |name: &str| Some(json!({ "name": name, "scopes": ["root"] }));
    let path = format!("/notifications/{id}");

    send(&c.state, "POST", "/api-keys", Some(&c.admin_token), create("quiet")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(bodies.lock().unwrap().is_empty(), "{bodies:?}");

    let (status, value) = send(
        &c.state,
        "PATCH",
        &path,
        Some(&c.owner1_token),
        Some(json!({ "security_alert": true })),
    )
    .await;
    assert!(status.is_success(), "{status} {value}");
    for name in ["one", "two", "three"] {
        send(&c.state, "POST", "/api-keys", Some(&c.owner1_token), create(name)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let sent = bodies.lock().unwrap().iter().filter(|b| b.contains("API key")).count();
    assert_eq!(sent, 1, "{bodies:?}");
}

#[tokio::test]
async fn a_channel_limited_to_a_project_gets_no_events_of_another() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let (url, bodies) = sink().await;
    let id = channel(&c.state, &c.org1, &url).await;
    let path = format!("/notifications/{id}");

    let (status, _) = send(
        &c.state,
        "PATCH",
        &path,
        Some(&c.owner1_token),
        Some(json!({ "project_ids": [c.p3] })),
    )
    .await;
    assert!(status.is_client_error(), "another organization's project: {status}");
    let (status, value) = send(
        &c.state,
        "PATCH",
        &path,
        Some(&c.owner1_token),
        Some(json!({ "project_ids": [c.p1] })),
    )
    .await;
    assert!(status.is_success(), "{status} {value}");
    assert_eq!(value["project_ids"], json!([c.p1]));

    let event = oxploy_notifications::NotificationEvent::AppDeploy;
    let message = |title: &str| oxploy_notifications::NotificationMessage::new(title, "body");
    for (sent, subscribed) in [
        (message("of-b").service(&c.app_p2), 0),
        (message("of-b-project").project(&c.p2), 0),
        (message("of-nothing"), 0),
        (message("of-a").service(&c.app_p1_e1), 1),
        (message("of-a-project").project(&c.p1), 1),
    ] {
        let report = oxploy_notifications::dispatch_event(&c.state.db, event, &sent).await.unwrap();
        assert_eq!(report.subscribed, subscribed, "{}", sent.title);
    }
    assert_eq!(bodies.lock().unwrap().len(), 2, "{bodies:?}");
}

#[tokio::test]
async fn a_channel_of_deleted_projects_is_saved_and_stays_limited() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let (url, bodies) = sink().await;
    let id = channel(&c.state, &c.org1, &url).await;
    let path = format!("/notifications/{id}");
    let save = async |body: Value| {
        let (status, value) =
            send(&c.state, "PATCH", &path, Some(&c.owner1_token), Some(body)).await;
        assert!(status.is_success(), "{status} {value}");
        value
    };
    let delete = async |project: &str| {
        oxploy_infra::db::entities::project::Entity::delete_by_id(project.to_owned())
            .exec(&c.state.db)
            .await
            .unwrap();
    };

    save(json!({ "project_ids": [c.p1, c.p2] })).await;
    delete(&c.p2).await;
    let value = save(json!({ "project_ids": [c.p1, c.p2] })).await;
    assert_eq!(value["project_ids"], json!([c.p1]));

    delete(&c.p1).await;
    let value = save(json!({ "project_ids": [c.p1] })).await;
    assert_eq!(value["project_ids"], json!([]));
    let value = save(json!({ "name": "renamed" })).await;
    assert_eq!(value["project_ids"], json!([]), "not saying anything keeps the limit");

    let message =
        oxploy_notifications::NotificationMessage::new("of-another", "body").project(&c.p3);
    let event = oxploy_notifications::NotificationEvent::AppDeploy;
    let report = oxploy_notifications::dispatch_event(&c.state.db, event, &message).await.unwrap();
    assert_eq!(report.subscribed, 0);
    assert!(bodies.lock().unwrap().is_empty());

    let value = save(json!({ "project_ids": [] })).await;
    assert_eq!(value["project_ids"], Value::Null);
}
