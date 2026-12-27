#![allow(clippy::expect_used, clippy::unwrap_used)]

use oxploy_infra::db::entities::{api_key, custom_notification, enums, notification};
use oxploy_infra::db::services::{auth, core, infra};
use oxploy_jobs::backup_safety::mark_destination_unusable;
use oxploy_jobs::token_expiry::check_api_token_expiry_at;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn organization_with_channel(
    db: &DatabaseConnection,
    sink: &MockServer,
    name: &str,
    admin: bool,
) -> (String, String) {
    let user = auth::create_user(db, format!("{name}@example.test"), admin).await.unwrap();
    let org = core::create_organization(db, name.to_owned(), user.id.clone()).await.unwrap();
    custom_notification::ActiveModel {
        custom_id: Set(format!("custom-{name}")),
        endpoint: Set(format!("{}/{name}", sink.uri())),
        headers: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    notification::ActiveModel {
        notification_id: Set(format!("notification-{name}")),
        name: Set(name.to_owned()),
        notification_type: Set(enums::NotificationType::Custom),
        created_at: Set("2026-12-11T00:00:00Z".to_owned()),
        updated_at: Set("2026-12-11T00:00:00Z".to_owned()),
        custom_id: Set(Some(format!("custom-{name}"))),
        organization_id: Set(org.id.clone()),
        api_token_expiring: Set(true),
        backup_failed: Set(true),
        app_deploy: Set(false),
        app_build_error: Set(false),
        database_backup: Set(false),
        volume_backup: Set(false),
        server_backup: Set(false),
        server_restart: Set(false),
        docker_cleanup: Set(false),
        server_threshold: Set(false),
        container_status_changed: Set(false),
        restart_limit_reached: Set(false),
        image_update_available: Set(false),
        proxy_outdated: Set(false),
        proxy_down: Set(false),
        server_updates_pending: Set(false),
        cloud_provision_failed: Set(false),
        app_unhealthy: Set(false),
        server_unreachable: Set(false),
        high_disk_usage: Set(false),
        certificate_expiring: Set(false),
        scheduled_task: Set(false),
        swarm_unhealthy: Set(false),
        version_mismatch: Set(false),
        weekly_digest: Set(false),
        observability_alarm: Set(false),
        security_alert: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();
    (org.id, user.id)
}

async fn heard(sink: &MockServer) -> Vec<String> {
    sink.received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().trim_start_matches('/').to_owned())
        .collect()
}

async fn fixture() -> (DatabaseConnection, MockServer, String, String) {
    let db = oxploy_test_support::db::create_test_db().await;
    let sink = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&sink).await;
    organization_with_channel(&db, &sink, "home", true).await;
    let (org, user) = organization_with_channel(&db, &sink, "tenant", false).await;
    (db, sink, org, user)
}

#[tokio::test]
async fn an_expiring_token_is_told_to_the_organization_of_its_owner() {
    if skip_without_database().await {
        return;
    }
    let (db, sink, _, user) = fixture().await;
    let now = chrono::Utc::now().naive_utc();
    let key = auth::create_api_key(&db, "ci".to_owned(), "hash".to_owned(), "abc".to_owned(), user)
        .await
        .unwrap();
    let mut active: api_key::ActiveModel = key.into();
    active.created_at = Set(now - chrono::Duration::days(30));
    active.expires_at = Set(Some(now + chrono::Duration::days(2)));
    active.update(&db).await.unwrap();

    check_api_token_expiry_at(&db, now).await.unwrap();
    assert_eq!(heard(&sink).await, ["tenant"]);
}

#[tokio::test]
async fn an_unusable_destination_is_told_to_its_organization() {
    if skip_without_database().await {
        return;
    }
    let (db, sink, org, _) = fixture().await;
    let destination = infra::create_destination(
        &db,
        "bucket".to_owned(),
        "access".to_owned(),
        "secret".to_owned(),
        "bucket".to_owned(),
        "region".to_owned(),
        "https://s3.example.test".to_owned(),
        org,
    )
    .await
    .unwrap();

    assert!(mark_destination_unusable(&db, &destination.destination_id, "refused").await);
    assert_eq!(heard(&sink).await, ["tenant"]);
}
