//! SERVICE_URL_* and SERVICE_FQDN_* follow the domains only while nobody
//! edited them.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use axum::http::StatusCode;
use common::{Cast, call, cast, skip_without_database};
use oxploy_infra::db::entities::{compose, domain};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, Set};

const FILE: &str = "services:\n  web:\n    image: a\n    environment:\n      - SERVICE_URL_APP\n  api:\n    image: a\n    environment:\n      - SERVICE_URL_API\n";

async fn new_stack(c: &Cast, name: &str, env: Option<&str>) -> compose::Model {
    let row = oxploy_infra::db::services::core::create_compose(
        &c.state.db,
        name.to_owned(),
        name.to_owned(),
        c.e1.clone(),
        FILE.to_owned(),
        oxploy_infra::db::entities::enums::SourceTypeCompose::Raw,
    )
    .await
    .unwrap();
    let mut active = row.into_active_model();
    active.env = Set(env.map(str::to_owned));
    active.update(&c.state.db).await.unwrap()
}

async fn deploy(c: &Cast, id: &str) -> Vec<(String, String)> {
    let (status, body) =
        call(&c.state, "POST", &format!("/compose/{id}/deploy"), Some(&c.owner1_token), Some("{}"))
            .await;
    assert!(status.is_success(), "{status} {body}");
    let (status, body) =
        call(&c.state, "GET", &format!("/compose/{id}/environment"), Some(&c.owner1_token), None)
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    oxploy_domain::env::parse_stored_env(body["env"].as_str().unwrap_or_default())
}

fn value<'a>(env: &'a [(String, String)], key: &str) -> &'a str {
    &env.iter().find(|(name, _)| name == key).unwrap_or_else(|| panic!("no {key}: {env:?}")).1
}

async fn set_env(c: &Cast, id: &str, env: &[(String, String)]) {
    let row = compose::Entity::find_by_id(id.to_owned()).one(&c.state.db).await.unwrap().unwrap();
    let text: String =
        env.iter().map(|(k, v)| [k.as_str(), "=", v.as_str(), "\n"].concat()).collect();
    let mut active = row.into_active_model();
    active.env = Set(Some(text));
    active.update(&c.state.db).await.unwrap();
}

async fn move_domain(c: &Cast, id: &str, service: &str, host: &str) {
    for row in domain::Entity::find()
        .filter(domain::Column::ComposeId.eq(id.to_owned()))
        .filter(domain::Column::ServiceName.eq(service.to_owned()))
        .all(&c.state.db)
        .await
        .unwrap()
    {
        let mut active = row.into_active_model();
        active.host = Set(host.to_owned());
        active.update(&c.state.db).await.unwrap();
    }
}

#[tokio::test]
async fn an_edited_value_is_kept_and_an_untouched_one_follows_its_domain() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let id = new_stack(&c, "magic-one", None).await.compose_id;
    let mut env = deploy(&c, &id).await;
    assert!(value(&env, "SERVICE_URL_APP").ends_with(".sslip.io"), "{env:?}");

    for (key, stored) in &mut env {
        if key == "SERVICE_URL_APP" {
            *stored = "https://app.example.com".to_owned();
        }
    }
    set_env(&c, &id, &env).await;
    move_domain(&c, &id, "api", "api.example.com").await;
    let env = deploy(&c, &id).await;
    assert_eq!(value(&env, "SERVICE_URL_APP"), "https://app.example.com");
    assert_eq!(value(&env, "SERVICE_URL_API"), "http://api.example.com");

    move_domain(&c, &id, "api", "api2.example.com").await;
    let env = deploy(&c, &id).await;
    assert_eq!(value(&env, "SERVICE_URL_API"), "http://api2.example.com");
    assert_eq!(value(&env, "SERVICE_FQDN_API"), "api2.example.com");
    assert_eq!(value(&env, "SERVICE_URL_APP"), "https://app.example.com");
}

#[tokio::test]
async fn without_a_record_only_a_generated_host_follows() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let env = "SERVICE_URL_APP=https://legacy.example.com\nSERVICE_URL_API=http://api-magic-two.10-0-0-9.sslip.io\n";
    let id = new_stack(&c, "magic-two", Some(env)).await.compose_id;
    for service in ["web", "api"] {
        domain::ActiveModel {
            domain_id: Set(format!("d-{service}")),
            host: Set(format!("{service}.shop.example.com")),
            https: Set(false),
            port: Set(None),
            service_name: Set(Some(service.to_owned())),
            domain_type: Set(Some(oxploy_infra::db::entities::enums::DomainType::Compose)),
            unique_config_key: Set(Some(if service == "web" { 1 } else { 2 })),
            created_at: Set("2026-12-01T00:00:00Z".to_owned()),
            compose_id: Set(Some(id.clone())),
            certificate_type: Set(oxploy_infra::db::entities::enums::CertificateType::None),
            strip_path: Set(false),
            enabled: Set(true),
            forward_auth_enabled: Set(false),
            ..Default::default()
        }
        .insert(&c.state.db)
        .await
        .unwrap();
    }
    let env = deploy(&c, &id).await;
    assert_eq!(value(&env, "SERVICE_URL_APP"), "https://legacy.example.com");
    assert_eq!(value(&env, "SERVICE_URL_API"), "http://api.shop.example.com");
}
