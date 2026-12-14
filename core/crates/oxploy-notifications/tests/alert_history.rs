//! P13.S04 acceptance: an alert appears in history and can be closed, the
//! weekly digest reaches a test channel on schedule (and is skipped, with
//! nothing sent, while disabled), and the routing coverage report lists an
//! unrouted event until a route covers it. All against real Postgres with a
//! custom-webhook sink.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use oxploy_notifications::alert_history::{
    AlertHistoryState, AlertListFilter, close_alert, get_alert, list_alerts, record_alert,
};
use oxploy_notifications::digest::{get_or_init_settings, send_weekly_digest_at, update_settings};
use oxploy_notifications::fanout::server_threshold_recovered_message;
use oxploy_notifications::fanout::{FanoutReport, dispatch_event, server_threshold_message};
use oxploy_notifications::routing::{CreateRouteInput, coverage_report, resolve_target_channels};
use oxploy_notifications::throttle::{
    AlertKey, ThrottlePolicy, dispatch_firing_at, dispatch_recovery_at,
};
use oxploy_notifications::types::{NotificationEvent, Severity};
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
async fn alert_history_records_lists_inspects_and_closes() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let message = server_threshold_message("srv-1", "cpu", 99.0, 90.0);
    let report = FanoutReport { subscribed: 2, delivered: 1 };
    let record = record_alert(
        &db,
        NotificationEvent::ServerThreshold,
        Some("server_metric"),
        Some("srv-1:cpu"),
        &message,
        report,
    )
    .await
    .unwrap();
    assert_eq!(record.state, AlertHistoryState::Open);
    assert_eq!(record.channels_subscribed, 2);
    assert_eq!(record.channels_delivered, 1);
    assert_eq!(record.occurrences, 1);

    let page = list_alerts(
        &db,
        &AlertListFilter {
            state: Some(AlertHistoryState::Open),
            event: Some("server_threshold".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, record.id);

    let inspected = get_alert(&db, &record.id).await.unwrap().expect("the recorded alert");
    assert_eq!(inspected.title, message.title);
    assert_eq!(inspected.body, message.body);
    assert!(get_alert(&db, "no-such-alert").await.unwrap().is_none());

    let closed = close_alert(&db, &record.id, Some("op-1"), Some("ack"))
        .await
        .unwrap()
        .expect("the alert to close");
    assert_eq!(closed.state, AlertHistoryState::Closed);
    assert_eq!(closed.resolution.as_deref(), Some("manual"));
    assert_eq!(closed.resolved_by.as_deref(), Some("op-1"));
    assert_eq!(closed.resolution_note.as_deref(), Some("ack"));
    assert!(closed.resolved_at.is_some());

    let page = list_alerts(&db, &AlertListFilter::default()).await.unwrap();
    assert_eq!(page.items[0].state, AlertHistoryState::Closed);
    assert!(close_alert(&db, "no-such-alert", None, None).await.unwrap().is_none());
}

#[tokio::test]
async fn alert_history_fanout_and_throttle_lifecycle() {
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

    // A plain fan-out delivery is recorded as an open alert.
    let message = server_threshold_message("srv-9", "memory", 95.0, 90.0);
    let report = dispatch_event(&db, NotificationEvent::ServerThreshold, &message).await.unwrap();
    assert_eq!(report.delivered, 1);
    let page = list_alerts(
        &db,
        &AlertListFilter { event: Some("server_threshold".to_owned()), ..Default::default() },
    )
    .await
    .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].state, AlertHistoryState::Open);
    assert_eq!(page.items[0].channels_delivered, 1);

    // The throttled path folds repeated firings into one open alert and a
    // recovery resolves it.
    let key = AlertKey::server_metric(NotificationEvent::ServerThreshold, "srv-9", "memory");
    let start = at("2026-12-11T12:00:00Z");
    for minute in 0..3 {
        dispatch_firing_at(
            &db,
            &key,
            &message,
            ThrottlePolicy::default(),
            start + Duration::minutes(minute),
        )
        .await
        .unwrap();
    }
    dispatch_recovery_at(
        &db,
        &key,
        &server_threshold_recovered_message("srv-9", "memory", 10.0, 90.0),
        start + Duration::minutes(10),
    )
    .await
    .unwrap();

    let page = list_alerts(
        &db,
        &AlertListFilter {
            state: Some(AlertHistoryState::Resolved),
            event: Some("server_threshold".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        page.items.iter().any(|a| a.resolution.as_deref() == Some("recovered")),
        "the throttled alert resolved on recovery: {page:?}"
    );
}

#[tokio::test]
async fn alert_history_digest_reaches_test_channel_on_schedule() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = fake_sink().await;
    common::seed_custom_channel(
        &db,
        &format!("{}/notify", server.uri()),
        &[NotificationEvent::WeeklyDigest],
    )
    .await;

    // Disabled in settings: the scheduled pass sends nothing.
    update_settings(&db, Some(false), None).await.unwrap();
    let now = at("2026-12-11T12:00:00Z");
    let skipped = send_weekly_digest_at(&db, now, false).await.unwrap();
    assert!(skipped.skipped_disabled);
    assert_eq!(received_bodies(&server).await.len(), 0, "a disabled digest sends nothing");

    // Enabled: the scheduled pass delivers one digest to the test channel
    // and stamps the settings watermark.
    update_settings(&db, Some(true), None).await.unwrap();
    let sent = send_weekly_digest_at(&db, now, false).await.unwrap();
    assert!(!sent.skipped_disabled);
    assert_eq!(sent.report.delivered, 1);
    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("Weekly Digest"), "the delivery is the digest: {bodies:?}");
    assert!(bodies[0].contains("weekly_digest"), "the digest names its event: {bodies:?}");

    let settings = get_or_init_settings(&db).await.unwrap();
    assert_eq!(settings.last_sent_at, Some(now));

    // The digest itself lands in alert history as delivered/resolved.
    let page = list_alerts(
        &db,
        &AlertListFilter { event: Some("weekly_digest".to_owned()), ..Default::default() },
    )
    .await
    .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].state, AlertHistoryState::Resolved);
    assert_eq!(page.items[0].resolution.as_deref(), Some("delivered"));
}

#[tokio::test]
async fn alert_history_routing_coverage_lists_unrouted_events() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = fake_sink().await;
    let channel_id = common::seed_custom_channel(
        &db,
        &format!("{}/notify", server.uri()),
        &[NotificationEvent::AppDeploy],
    )
    .await;

    let before = coverage_report(&db).await.unwrap();
    assert!(before.any_channel_configured);
    assert_eq!(before.total_events, NotificationEvent::ALL.len());
    assert_eq!(before.routed_count, 1, "only app_deploy reaches the one channel");
    assert!(
        before.unrouted_events.iter().any(|e| e == "backup_failed"),
        "backup_failed is listed as unrouted: {:?}",
        before.unrouted_events
    );
    let backup_failed = before
        .events
        .iter()
        .find(|e| e.event == "backup_failed")
        .expect("coverage row for backup_failed");
    assert!(!backup_failed.routed);
    assert_eq!(backup_failed.channel_ids, Vec::<String>::new());

    // A routing rule covering backup_failed routes it to the channel even
    // though the channel flag is off, and the report follows.
    oxploy_notifications::routing::create_route(
        &db,
        CreateRouteInput {
            name: "backups-to-sink".to_owned(),
            enabled: true,
            match_all_events: false,
            events: vec!["backup_failed".to_owned()],
            min_severity: Severity::Info,
            max_severity: Severity::Error,
            channel_ids: vec![channel_id.clone()],
        },
    )
    .await
    .unwrap();

    let targets = resolve_target_channels(&db, NotificationEvent::BackupFailed, Severity::Error)
        .await
        .unwrap();
    assert_eq!(targets.len(), 1, "the route delivers backup_failed to the channel");
    assert_eq!(targets[0].notification_id, channel_id);

    let after = coverage_report(&db).await.unwrap();
    assert_eq!(after.routed_count, 2);
    assert!(!after.unrouted_events.iter().any(|e| e == "backup_failed"));
    let backup_failed = after
        .events
        .iter()
        .find(|e| e.event == "backup_failed")
        .expect("coverage row for backup_failed");
    assert!(backup_failed.routed);
    assert_eq!(backup_failed.channel_ids, vec![channel_id]);
    assert_eq!(backup_failed.route_ids.len(), 1);
}
