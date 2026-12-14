#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::*;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use sea_orm::EntityTrait;
use serde_json::json;

/// One call against the outer application router (`oxploy_api::app`), where
/// the trusted-origins layer lives, with an explicit Host and Origin.
async fn app_call(
    state: &AppState,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<&str>,
    origin: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let app = oxploy_api::app(state.clone());
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "localhost:3000")
        .header("x-forwarded-for", "127.0.0.1");
    if let Some(token) = token {
        builder = builder.header(header::COOKIE, format!("__Host-oxploy_session={token}"));
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Body::from(body.unwrap_or_default().to_owned())).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

// ------------------------------------------------------------------ P14.S12

/// IAM-040: a write from an origin outside the list is refused with 403,
/// the panel's own origin and origin-less clients (CLI/API) pass, GETs are
/// not held, the SAML ACS is not held, and the stored instance list holds.
#[tokio::test]
async fn trusted_origins_refuses_evil_origin_and_passes_own() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let create = json!({ "name": "origin-probe", "organization_id": c.org1 }).to_string();

    let (status, body) = app_call(
        s,
        "POST",
        "/api/v1/projects",
        Some(&c.owner1_token),
        Some(&create),
        Some("https://evil.example"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "evil origin write: {body}");
    assert!(body.to_string().contains("not one this panel trusts"), "{body}");

    // The panel's own address passes (the default admin_url host header).
    let (status, body) = app_call(
        s,
        "POST",
        "/api/v1/projects",
        Some(&c.owner1_token),
        Some(&create),
        Some("http://localhost:3000"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "own origin passes: {body}");

    // No Origin header (CLI, API client) passes.
    let create2 = json!({ "name": "origin-probe-2", "organization_id": c.org1 }).to_string();
    let (status, body) =
        app_call(s, "POST", "/api/v1/projects", Some(&c.owner1_token), Some(&create2), None).await;
    assert_eq!(status, StatusCode::OK, "origin-less passes: {body}");

    // A GET is not held even from an evil origin.
    let (status, _) = app_call(
        s,
        "GET",
        "/api/v1/projects",
        Some(&c.owner1_token),
        None,
        Some("https://evil.example"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // The SAML assertion consumer is posted to from the IdP's own site: it
    // is not held (the request then fails downstream on its form, never 403
    // from the origins layer).
    let (status, body) = app_call(
        s,
        "POST",
        "/api/v1/sso/some-provider/acs",
        None,
        Some(""),
        Some("https://idp.example"),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN, "ACS must not be origin-held: {body}");

    // An instance-listed origin passes; a non-admin may not read the list.
    let (status, _) = app_call(
        s,
        "PUT",
        "/api/v1/sso/trusted-origins",
        Some(&c.member_token),
        Some(r#"{"origins":["https://evil.example"]}"#),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only administrators keep the list");
    expect(
        s,
        "PUT",
        "/sso/trusted-origins",
        &c.platform_token,
        Some(r#"{"origins":["https://partner.example"]}"#),
        StatusCode::OK,
    )
    .await;
    let create3 = json!({ "name": "origin-probe-3", "organization_id": c.org1 }).to_string();
    let (status, body) = app_call(
        s,
        "POST",
        "/api/v1/projects",
        Some(&c.owner1_token),
        Some(&create3),
        Some("https://partner.example"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "listed origin passes: {body}");

    // The list lives on the instance settings row, once.
    let listed =
        expect(s, "GET", "/sso/trusted-origins", &c.platform_token, None, StatusCode::OK).await;
    assert!(
        listed["origins"]
            .as_array()
            .is_some_and(|a| a.iter().any(|o| o == "https://partner.example")),
        "{listed}"
    );
}

/// IAM-040 (migration half): the finished schema has the instance list and
/// no per-user `trustedOrigins` column.
#[tokio::test]
async fn trusted_origins_schema_has_instance_list_not_user_column() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    let rows =
        oxploy_infra::db::entities::web_server_settings::Entity::find().all(&db).await.unwrap();
    assert!(rows.is_empty(), "fresh schema, no settings row yet");
    let cols: Vec<(String, String)> = sea_orm::ConnectionTrait::query_all(
        &db,
        sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = current_schema() AND \
             ((table_name = 'user' AND column_name = 'trustedOrigins') OR \
              (table_name = 'web_server_settings' AND column_name = 'trusted_origins')) \
             ORDER BY table_name",
        ),
    )
    .await
    .unwrap()
    .iter()
    .map(|r| {
        (
            r.try_get::<String>("", "table_name").unwrap(),
            r.try_get::<String>("", "column_name").unwrap(),
        )
    })
    .collect();
    assert_eq!(
        cols,
        vec![("web_server_settings".to_owned(), "trusted_origins".to_owned())],
        "the user column is dropped and the instance column exists: {cols:?}"
    );
}
