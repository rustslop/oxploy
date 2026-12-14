//! P13.S02 acceptance: 100 failures in a row send one alert, a recovery
//! sends one message, a restart in between does not re-send, a condition
//! still firing past the re-alert interval sends once more, and deployment
//! and backup result events are never throttled. State lives in Postgres
//! (notification_throttle), deliveries land on a fake webhook sink.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use oxploy_notifications::fanout::{
    app_deploy_message, database_backup_message, server_threshold_message,
    server_threshold_recovered_message,
};
use oxploy_notifications::throttle::{
    AlertKey, AlertState, SendReason, ThrottleOutcome, ThrottlePolicy, current_state,
    dispatch_firing_at, dispatch_recovery_at,
};
use oxploy_notifications::types::{NotificationEvent, NotificationMessage};
use oxploy_test_support::skip_without_database;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn at(text: &str) -> OffsetDateTime {
    OffsetDateTime::parse(text, &Rfc3339).expect("fixed test timestamp")
}

async fn fake_sink() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    server
}

async fn received_bodies(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .expect("wiremock records requests")
        .iter()
        .map(|r| String::from_utf8(r.body.clone()).unwrap())
        .collect()
}

#[tokio::test]
async fn throttle_100_failures_send_one_alert() {
    if skip_without_database().await {
        return;
    }
    let (db, url) = oxploy_test_support::db::create_test_db_with_url().await;
    let server = fake_sink().await;
    common::seed_custom_channel(
        &db,
        &format!("{}/notify", server.uri()),
        &[NotificationEvent::ServerThreshold],
    )
    .await;

    let key = AlertKey::server_metric(NotificationEvent::ServerThreshold, "srv-1", "cpu");
    let message = server_threshold_message("srv-1", "cpu", 99.0, 90.0);
    let start = at("2026-12-11T12:00:00Z");
    let policy = ThrottlePolicy::default();

    let mut sent = 0usize;
    for _ in 0..100 {
        match dispatch_firing_at(&db, &key, &message, policy, start).await.unwrap() {
            ThrottleOutcome::Sent { reason, .. } => {
                assert_eq!(reason, SendReason::StateChanged);
                sent += 1;
            }
            ThrottleOutcome::Suppressed { .. } => {}
            other => panic!("unexpected outcome for a repeated firing: {other:?}"),
        }
    }
    assert_eq!(sent, 1, "100 failures in a row send exactly one alert");
    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("cpu"), "the one alert names the metric: {bodies:?}");

    let record = current_state(&db, &key).await.unwrap().expect("throttle row persisted");
    assert_eq!(record.state, AlertState::Firing);
    assert_eq!(record.consecutive_triggers, 100);

    // A restart in between does not re-send: a fresh connection to the same
    // schema still sees the firing state in Postgres.
    drop(db);
    let db = sea_orm::Database::connect(&url).await.expect("reconnect after restart");
    let outcome = dispatch_firing_at(&db, &key, &message, policy, start + Duration::minutes(1))
        .await
        .unwrap();
    assert!(
        matches!(outcome, ThrottleOutcome::Suppressed { .. }),
        "after a restart the firing alert stays suppressed: {outcome:?}"
    );
    assert_eq!(received_bodies(&server).await.len(), 1, "the restart sent nothing");

    // Still inside the re-alert interval: suppressed. Past it: one more alert.
    let outcome = dispatch_firing_at(
        &db,
        &key,
        &message,
        policy,
        start + Duration::hours(5) + Duration::minutes(59),
    )
    .await
    .unwrap();
    assert!(matches!(outcome, ThrottleOutcome::Suppressed { .. }), "{outcome:?}");
    let outcome =
        dispatch_firing_at(&db, &key, &message, policy, start + Duration::hours(6)).await.unwrap();
    assert!(
        matches!(outcome, ThrottleOutcome::Sent { reason: SendReason::RealertIntervalElapsed, .. }),
        "past the 6h interval the alert is sent again: {outcome:?}"
    );
    assert_eq!(received_bodies(&server).await.len(), 2);
}

#[tokio::test]
async fn throttle_recovery_sends_one_message() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = fake_sink().await;
    common::seed_custom_channel(
        &db,
        &format!("{}/notify", server.uri()),
        &[NotificationEvent::ServerThreshold],
    )
    .await;

    let key = AlertKey::server_metric(NotificationEvent::ServerThreshold, "srv-1", "cpu");
    let firing = server_threshold_message("srv-1", "cpu", 99.0, 90.0);
    let recovered = server_threshold_recovered_message("srv-1", "cpu", 40.0, 90.0);
    let start = at("2026-12-11T12:00:00Z");
    let policy = ThrottlePolicy::default();

    for minute in 0..3 {
        dispatch_firing_at(&db, &key, &firing, policy, start + Duration::minutes(minute))
            .await
            .unwrap();
    }
    assert_eq!(received_bodies(&server).await.len(), 1);

    let outcome =
        dispatch_recovery_at(&db, &key, &recovered, start + Duration::minutes(5)).await.unwrap();
    assert!(outcome.was_sent(), "the recovery transition sends: {outcome:?}");
    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 2, "exactly one recovery message");
    assert!(bodies[1].contains("recovered"), "the second delivery is the recovery: {bodies:?}");

    // Healthy observations while already ok send nothing, across calls.
    for minute in 6..9 {
        let outcome =
            dispatch_recovery_at(&db, &key, &recovered, start + Duration::minutes(minute))
                .await
                .unwrap();
        assert_eq!(outcome, ThrottleOutcome::NotFiring);
    }
    assert_eq!(received_bodies(&server).await.len(), 2, "repeated recoveries send nothing");

    // A fresh episode after recovery alerts again on the state change.
    let outcome = dispatch_firing_at(&db, &key, &firing, policy, start + Duration::minutes(10))
        .await
        .unwrap();
    assert!(
        matches!(outcome, ThrottleOutcome::Sent { reason: SendReason::StateChanged, .. }),
        "{outcome:?}"
    );
    assert_eq!(received_bodies(&server).await.len(), 3);
}

#[tokio::test]
async fn throttle_exempt_events_are_never_throttled() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = fake_sink().await;
    common::seed_custom_channel(
        &db,
        &format!("{}/notify", server.uri()),
        &[NotificationEvent::AppDeploy, NotificationEvent::DatabaseBackup],
    )
    .await;

    let start = at("2026-12-11T12:00:00Z");
    let policy = ThrottlePolicy::default();
    let cases: Vec<(NotificationEvent, NotificationMessage)> = vec![
        (NotificationEvent::AppDeploy, app_deploy_message("web", Some("img:1"))),
        (NotificationEvent::DatabaseBackup, database_backup_message("pg", "backups/pg/x.dump", 42)),
    ];
    for (event, message) in &cases {
        let key = AlertKey::application(*event, "res-1");
        for second in 0..3 {
            let outcome =
                dispatch_firing_at(&db, &key, message, policy, start + Duration::seconds(second))
                    .await
                    .unwrap();
            assert!(
                matches!(outcome, ThrottleOutcome::Sent { reason: SendReason::Exempt, .. }),
                "{event} result #{second} bypasses the throttle: {outcome:?}"
            );
        }
    }
    assert_eq!(
        received_bodies(&server).await.len(),
        6,
        "every deployment and backup result is delivered"
    );
}
