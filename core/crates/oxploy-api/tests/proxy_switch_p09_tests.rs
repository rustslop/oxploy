//! P09.S31 at the database level: regenerating a server's routes for a
//! proxy switch writes the running preview's and the auth service's
//! routes through the new proxy and removes the files the old proxy
//! read. (The live switch through `POST /servers/{id}/proxy` is
//! `proxy_switch_routes` in the E2E runner.)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;

use common::cast;
use oxploy_infra::db::entities::enums::ApplicationStatus;
use sea_orm::{ActiveModelTrait, Set};

#[tokio::test]
async fn regenerate_writes_preview_and_auth_routes_for_the_new_proxy() {
    if common::skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let db = &cast.state.db;
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();

    // A running preview of the cast's application.
    let preview_app_name = "switchpreview-pr-7";
    oxploy_infra::db::entities::preview_deployment::ActiveModel {
        preview_deployment_id: Set("preview-1".to_owned()),
        branch: Set("feature-x".to_owned()),
        pull_request_id: Set("7".to_owned()),
        pull_request_number: Set("7".to_owned()),
        pull_request_url: Set("https://example.invalid/pull/7".to_owned()),
        pull_request_title: Set("Seven".to_owned()),
        pull_request_comment_id: Set(String::new()),
        preview_status: Set(ApplicationStatus::Running),
        app_name: Set(preview_app_name.to_owned()),
        application_id: Set(cast.app_p1_e1.clone()),
        domain_id: Set(None),
        created_at: Set("2026-12-14T00:00:00Z".to_owned()),
        expires_at: Set(None),
        docker_tag: Set(None),
    }
    .insert(db)
    .await
    .unwrap();

    // The auth service of the local host.
    oxploy_infra::db::entities::forward_auth_settings::ActiveModel {
        forward_auth_settings_id: Set("fas-1".to_owned()),
        server_id: Set(None),
        auth_domain: Set("auth.e2e.test".to_owned()),
        base_domain: Set("e2e.test".to_owned()),
        provider_id: Set(None),
        https: Set(false),
        certificate_type: Set(oxploy_infra::db::entities::enums::CertificateType::None),
        certificate_id: Set(None),
        custom_cert_resolver: Set(None),
        created_at: Set("2026-12-14T00:00:00Z".to_owned()),
    }
    .insert(db)
    .await
    .unwrap();

    // The old proxy's files stand where the switch removes them from.
    let dyn_dir = dir.path().join("traefik").join("dynamic");
    std::fs::create_dir_all(&dyn_dir).unwrap();
    std::fs::write(dyn_dir.join(format!("{preview_app_name}.yml")), "http: {}\n").unwrap();
    std::fs::write(dyn_dir.join("oxploy-forward-auth.yml"), "http: {}\n").unwrap();

    let switched = oxploy_api::routers::proxy_sync::regenerate_server_routes(
        db,
        &data_dir,
        None,
        oxploy_proxy::ProxyType::Traefik,
        oxploy_proxy::ProxyType::Caddy,
    )
    .await
    .unwrap_or_else(|e| panic!("regenerate failed: {e:?}"));

    assert_eq!(switched.previews.len(), 1, "{switched:?}");
    assert!(switched.previews[0].error.is_none(), "{switched:?}");
    let auth = switched.forward_auth.expect("forward auth listed");
    assert!(auth.error.is_none(), "{auth:?}");

    let sites = dir.path().join("caddy").join("sites");
    assert!(sites.join(format!("{preview_app_name}.caddy")).exists(), "caddy preview site");
    assert!(sites.join("oxploy-forward-auth.caddy").exists(), "caddy auth site");
    assert!(!dyn_dir.join(format!("{preview_app_name}.yml")).exists(), "traefik preview file gone");
    assert!(!dyn_dir.join("oxploy-forward-auth.yml").exists(), "traefik auth file gone");
    let preview_site =
        std::fs::read_to_string(sites.join(format!("{preview_app_name}.caddy"))).unwrap();
    assert!(preview_site.contains(preview_app_name), "{preview_site}");
}

#[tokio::test]
async fn switch_stores_the_proxy_type_on_a_fresh_settings_row() {
    if common::skip_without_database().await {
        return;
    }
    let cast = cast().await;
    // Nothing has stored the local settings row yet (a fresh install):
    // the switch must insert it, not update a row that is not there.
    let (status, answer) = common::call(
        &cast.state,
        "POST",
        "/servers/local/proxy",
        Some(&cast.platform_token),
        Some(&serde_json::json!({ "proxy_type": "caddy", "confirm": true }).to_string()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{answer}");
    let (_, settings) =
        common::call(&cast.state, "GET", "/settings", Some(&cast.platform_token), None).await;
    // The stored choice is visible through the proxy status endpoint.
    let (_, proxy) =
        common::call(&cast.state, "GET", "/servers/local/proxy", Some(&cast.platform_token), None)
            .await;
    assert_eq!(
        proxy.get("proxy_type").and_then(serde_json::Value::as_str),
        Some("caddy"),
        "settings={settings} proxy={proxy}"
    );
}

#[tokio::test]
async fn patch_settings_refuses_custom_https_without_certificate_on_caddy() {
    if common::skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let db = &cast.state.db;
    // The state a Caddy host cannot reach through the API alone: the
    // panel saved as custom over HTTPS with no certificate named.
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: sea_orm::Set("default".to_owned()),
        https: sea_orm::Set(false),
        certificate_type: sea_orm::Set(oxploy_infra::db::entities::enums::CertificateType::Custom),
        certificate_id: sea_orm::Set(None),
        proxy_type: sea_orm::Set("caddy".to_owned()),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();
    let (status, answer) = common::call(
        &cast.state,
        "PATCH",
        "/settings",
        Some(&cast.platform_token),
        Some(&serde_json::json!({ "https": true }).to_string()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let (_, settings) =
        common::call(&cast.state, "GET", "/settings", Some(&cast.platform_token), None).await;
    assert_eq!(
        settings.get("https").and_then(serde_json::Value::as_bool),
        Some(false),
        "{settings}"
    );
}
