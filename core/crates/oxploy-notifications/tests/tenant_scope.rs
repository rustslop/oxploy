#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use oxploy_infra::db::entities::{custom_notification, enums, notification};
use oxploy_infra::db::services::{auth, core};
use oxploy_notifications::digest::send_weekly_digest;
use oxploy_notifications::fanout::dispatch_event;
use oxploy_notifications::{
    AlertKey, NotificationEvent, NotificationMessage, ThrottlePolicy, notify_firing,
    notify_recovery,
};
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const EVENT: NotificationEvent = NotificationEvent::ServerUnreachable;

struct Tenant {
    org: String,
    name: &'static str,
}

struct World {
    db: DatabaseConnection,
    sink: MockServer,
    home: Tenant,
    alpha: Tenant,
    bravo: Tenant,
}

async fn channel(db: &DatabaseConnection, sink: &MockServer, tenant: &Tenant) {
    custom_notification::ActiveModel {
        custom_id: Set(format!("custom-{}", tenant.name)),
        endpoint: Set(format!("{}/{}", sink.uri(), tenant.name)),
        headers: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    let mut active = notification::ActiveModel {
        notification_id: Set(format!("notification-{}", tenant.name)),
        name: Set(tenant.name.to_owned()),
        notification_type: Set(enums::NotificationType::Custom),
        created_at: Set("2026-12-11T00:00:00Z".to_owned()),
        updated_at: Set("2026-12-11T00:00:00Z".to_owned()),
        custom_id: Set(Some(format!("custom-{}", tenant.name))),
        organization_id: Set(tenant.org.clone()),
        ..Default::default()
    };
    common::apply_flags(
        &mut active,
        &[EVENT, NotificationEvent::AppDeploy, NotificationEvent::WeeklyDigest],
    );
    active.insert(db).await.unwrap();
}

async fn tenant(db: &DatabaseConnection, name: &'static str, admin: bool) -> Tenant {
    let user = auth::create_user(db, format!("{name}@example.test"), admin).await.unwrap();
    let org = core::create_organization(db, name.to_owned(), user.id).await.unwrap();
    Tenant { org: org.id, name }
}

async fn world() -> World {
    let db = oxploy_test_support::db::create_test_db().await;
    let sink = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&sink).await;
    let home = tenant(&db, "home", true).await;
    let alpha = tenant(&db, "alpha", false).await;
    let bravo = tenant(&db, "bravo", false).await;
    for each in [&home, &alpha, &bravo] {
        channel(&db, &sink, each).await;
    }
    World { db, sink, home, alpha, bravo }
}

impl World {
    async fn heard(&self) -> Vec<String> {
        let mut heard: Vec<String> = self
            .sink
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|request| request.url.path().trim_start_matches('/').to_owned())
            .collect();
        heard.sort();
        self.sink.reset().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&self.sink)
            .await;
        heard
    }

    async fn send(&self, event: NotificationEvent, message: NotificationMessage) -> Vec<String> {
        dispatch_event(&self.db, event, &message).await.unwrap();
        self.heard().await
    }

    async fn server_of(&self, tenant: &Tenant) -> String {
        core::create_server(
            &self.db,
            format!("{}-server", tenant.name),
            "10.0.0.1".to_owned(),
            22,
            "root".to_owned(),
            format!("{}-server-app", tenant.name),
            tenant.org.clone(),
        )
        .await
        .unwrap()
        .server_id
    }
}

fn message() -> NotificationMessage {
    NotificationMessage::new("Title", "Body")
}

#[tokio::test]
async fn named_organizations_alone_take_the_message() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let mut sent = message();
    sent.organization_ids = Some(vec![w.alpha.org.clone(), w.bravo.org.clone()]);
    assert_eq!(w.send(EVENT, sent).await, ["alpha", "bravo"]);
}

#[tokio::test]
async fn a_project_or_service_reaches_only_its_organization() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let project =
        core::create_project(&w.db, "shop".to_owned(), w.alpha.org.clone()).await.unwrap();
    let environment =
        core::find_environments_by_project(&w.db, &project.project_id).await.unwrap().remove(0);
    let app = core::create_application(
        &w.db,
        "web".to_owned(),
        "shop-web-abc".to_owned(),
        environment.environment_id,
    )
    .await
    .unwrap();

    let deploy = NotificationEvent::AppDeploy;
    assert_eq!(w.send(deploy, message().project(&project.project_id)).await, ["alpha"]);
    assert_eq!(w.send(deploy, message().service(&app.application_id)).await, ["alpha"]);
    assert_eq!(w.send(deploy, message().service("shop-web-abc")).await, ["alpha"]);
}

#[tokio::test]
async fn a_server_reaches_only_the_organization_that_owns_it() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let server = w.server_of(&w.bravo).await;
    assert_eq!(w.send(EVENT, message().server(server)).await, ["bravo"]);
    assert_eq!(w.send(EVENT, message().server("local")).await, ["home"]);
}

#[tokio::test]
async fn an_owner_organization_reaches_only_itself() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    assert_eq!(w.send(EVENT, message().organization(&w.alpha.org)).await, ["alpha"]);
}

#[tokio::test]
async fn instance_messages_reach_only_platform_admin_organizations() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    assert_eq!(w.send(EVENT, message()).await, ["home"]);
    assert_eq!(w.send(EVENT, message().service("deleted-service")).await, ["home"]);

    common::set_enabled_events(&w.db, "notification-home", &[]).await;
    let nobody = Vec::<String>::new();
    assert_eq!(w.send(EVENT, message()).await, nobody, "never every organization instead");
}

#[tokio::test]
async fn throttled_alerts_and_their_recovery_follow_the_server() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let server = w.server_of(&w.bravo).await;
    let key = AlertKey::server(EVENT, server.clone());
    let policy = ThrottlePolicy::default();

    notify_firing(&w.db, &key, message().server(&server), policy).await;
    assert_eq!(w.heard().await, ["bravo"]);
    notify_firing(&w.db, &key, message().server(&server), policy).await;
    assert_eq!(w.heard().await, Vec::<String>::new());
    notify_recovery(&w.db, &key, message().server(&server)).await;
    assert_eq!(w.heard().await, ["bravo"]);
}

#[tokio::test]
async fn the_weekly_digest_reaches_only_platform_admin_organizations() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    send_weekly_digest(&w.db, true).await.unwrap();
    assert_eq!(w.heard().await, [w.home.name]);
}

#[tokio::test]
async fn a_single_organization_instance_gets_everything() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let sink = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&sink).await;
    let only = tenant(&db, "only", false).await;
    channel(&db, &sink, &only).await;

    for sent in [message(), message().server("local"), message().service("deleted-service")] {
        dispatch_event(&db, EVENT, &sent).await.unwrap();
    }
    assert_eq!(sink.received_requests().await.unwrap().len(), 3);
}
