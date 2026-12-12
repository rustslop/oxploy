//! P13.S01 acceptance: every catalog event added by that step renders
//! correctly on all twelve channels, returned messages carry their event
//! name, a disabled flag stops delivery, and an unknown event sends nothing.
//! Delivery is proven against the real fan-out on a migrated Postgres with
//! a custom-webhook channel pointing at a fake HTTP sink (wiremock).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use oxploy_notifications::digest::{
    DigestAlertsSummary, DigestBackupsSummary, DigestDeploymentsSummary, DigestServersSummary,
    WeeklyDigest, weekly_digest_message,
};
use oxploy_notifications::fanout::{
    StatusChange, api_token_expiring_message, backup_failed_message, backup_missing_message,
    certificate_expiring_message, container_status_changed_message, dispatch_event,
    high_disk_usage_message, image_update_message, notify_named, proxy_outdated_message,
    restart_limit_reached_message, scheduled_task_failure_message, scheduled_task_success_message,
    server_recovered_message, server_unreachable_message, server_updates_pending_message,
    swarm_recovered_message, swarm_unhealthy_message, version_matched_message,
    version_mismatch_message,
};
use oxploy_notifications::types::{NotificationEvent, NotificationMessage, Severity};
use oxploy_notifications::{
    DiscordSender, EmailSender, GotifySender, LarkSender, MattermostSender, NtfySender,
    PushoverSender, ResendSender, SlackSender, TeamsSender, TelegramSender, WebhookSender,
};
use oxploy_test_support::skip_without_database;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// One rendered-message case: the catalog event it belongs to, the message a
/// builder made for it, and a marker that must survive every channel format.
struct Case {
    event: NotificationEvent,
    message: NotificationMessage,
    marker: &'static str,
}

/// The ten events of P13.S01 (NTF-009 to NTF-018), one message per builder:
/// backup-failed, server-unreachable and scheduled-task have two builders
/// each, so thirteen cases for ten events.
fn s01_cases() -> Vec<Case> {
    vec![
        Case {
            event: NotificationEvent::ContainerStatusChanged,
            message: container_status_changed_message(StatusChange {
                resource_type: "application",
                kind: "Application",
                resource_id: "app-1",
                name: "s01marker-app",
                previous_status: "running",
                status: "down",
                reason: "the container exited",
                severity: Severity::Error,
            }),
            marker: "s01marker-app",
        },
        Case {
            event: NotificationEvent::RestartLimitReached,
            message: restart_limit_reached_message(
                "application",
                "Application",
                "app-1",
                "s01marker-app",
                3,
                3,
            ),
            marker: "s01marker-app",
        },
        Case {
            event: NotificationEvent::BackupFailed,
            message: backup_failed_message("s01marker-backup", "the destination was full"),
            marker: "s01marker-backup",
        },
        Case {
            event: NotificationEvent::BackupFailed,
            message: backup_missing_message("s01marker-backup", "48 hours", Some("2026-12-01")),
            marker: "s01marker-backup",
        },
        Case {
            event: NotificationEvent::ServerUnreachable,
            message: server_unreachable_message("s01marker-server", "no answer in 30s"),
            marker: "s01marker-server",
        },
        Case {
            event: NotificationEvent::ServerUnreachable,
            message: server_recovered_message("s01marker-server", Some("2 hours")),
            marker: "s01marker-server",
        },
        Case {
            event: NotificationEvent::HighDiskUsage,
            message: high_disk_usage_message("s01marker-server", "/dev/sda1", 95, 90, true),
            marker: "s01marker-server",
        },
        Case {
            event: NotificationEvent::ServerUpdatesPending,
            message: server_updates_pending_message("s01marker-server", 7, 2, true),
            marker: "s01marker-server",
        },
        Case {
            event: NotificationEvent::ProxyOutdated,
            message: proxy_outdated_message("s01marker-server", "v2.11", "v3.0"),
            marker: "s01marker-server",
        },
        Case {
            event: NotificationEvent::CertificateExpiring,
            message: certificate_expiring_message(
                "s01marker-server",
                "s01marker.example.com",
                "2026-12-20",
                5,
            ),
            marker: "s01marker.example.com",
        },
        Case {
            event: NotificationEvent::ApiTokenExpiring,
            message: api_token_expiring_message("s01marker-token", "2026-12-18", 3),
            marker: "s01marker-token",
        },
        Case {
            event: NotificationEvent::ScheduledTask,
            message: scheduled_task_success_message("s01marker-task", "echo hello"),
            marker: "s01marker-task",
        },
        Case {
            event: NotificationEvent::ScheduledTask,
            message: scheduled_task_failure_message(
                "s01marker-task",
                "echo hello",
                "exit code 1\nboom",
            ),
            marker: "s01marker-task",
        },
    ]
}

/// The ten catalog events of P13.S01.
fn s01_events() -> Vec<NotificationEvent> {
    vec![
        NotificationEvent::ContainerStatusChanged,
        NotificationEvent::RestartLimitReached,
        NotificationEvent::BackupFailed,
        NotificationEvent::ServerUnreachable,
        NotificationEvent::HighDiskUsage,
        NotificationEvent::ServerUpdatesPending,
        NotificationEvent::ProxyOutdated,
        NotificationEvent::CertificateExpiring,
        NotificationEvent::ApiTokenExpiring,
        NotificationEvent::ScheduledTask,
    ]
}

/// Render the message on every one of the twelve channels and return each
/// payload as text. Email renders as its HTML body and ntfy as its title
/// header plus plain-text body, matching what their send paths put out.
fn render_all_channels(message: &NotificationMessage) -> Vec<(&'static str, String)> {
    let client = || reqwest::Client::new();
    let json = |value: serde_json::Value| serde_json::to_string(&value).unwrap();
    vec![
        (
            "slack",
            json(
                SlackSender::new(client(), "https://hooks.example/wh", None::<String>)
                    .unwrap()
                    .build_payload(message),
            ),
        ),
        (
            "telegram",
            json(
                TelegramSender::with_base_url(
                    client(),
                    "https://api.telegram.org",
                    "123456:ABC",
                    "-1001234567890",
                    None::<String>,
                )
                .unwrap()
                .build_payload(message, None),
            ),
        ),
        ("discord", json(DiscordSender::build_payload(message))),
        ("email", EmailSender::build_html_body(message)),
        (
            "gotify",
            json(
                GotifySender::new(client(), "https://gotify.example", "tok", 5)
                    .unwrap()
                    .build_payload(message),
            ),
        ),
        (
            "ntfy",
            format!(
                "{} {}",
                NtfySender::build_title_header(message),
                NtfySender::build_body(message)
            ),
        ),
        ("webhook", json(WebhookSender::build_payload(message))),
        (
            "resend",
            json(
                ResendSender::new(
                    client(),
                    "re_test_key".to_owned(),
                    "from@example.com".to_owned(),
                    vec!["to@example.com".to_owned()],
                )
                .build_payload(message),
            ),
        ),
        (
            "mattermost",
            json(
                MattermostSender::new(
                    client(),
                    "https://mm.example/hook",
                    None::<String>,
                    None::<String>,
                )
                .unwrap()
                .build_payload(message),
            ),
        ),
        ("lark", json(LarkSender::build_payload(message))),
        ("teams", json(TeamsSender::build_payload(message))),
        (
            "pushover",
            json(
                PushoverSender::new(
                    client(),
                    "userkey".to_owned(),
                    "apitoken".to_owned(),
                    0,
                    None,
                    None,
                )
                .build_payload(message),
            ),
        ),
    ]
}

#[test]
fn events_render_on_all_twelve_channels() {
    let cases = s01_cases();
    assert_eq!(cases.len(), 13, "13 builders for the 10 events of P13.S01");
    for case in &cases {
        assert_eq!(
            case.message.fields.get("event").map(String::as_str),
            Some(case.event.as_str()),
            "builder for {} must stamp its event field",
            case.event
        );
        assert!(
            case.message.body.contains(case.marker),
            "builder for {} must put its marker in the body",
            case.event
        );
        let rendered = render_all_channels(&case.message);
        assert_eq!(rendered.len(), 12, "all twelve channels render");
        for (channel, payload) in &rendered {
            assert!(
                payload.contains(case.marker),
                "{channel} rendering of {} lost the marker: {payload}",
                case.event
            );
            assert!(
                payload.contains(case.message.title.as_str()),
                "{channel} rendering of {} lost the title: {payload}",
                case.event
            );
        }
    }
}

#[test]
fn events_email_html_escapes_the_message() {
    let message =
        NotificationMessage::new("Deploy <script>alert(1)</script>", "Body <b>bold</b> & more")
            .severity(Severity::Error)
            .field("app", "<script>alert(2)</script>");
    let html = EmailSender::build_html_body(&message);
    assert!(!html.contains("<script>"), "email HTML must not carry raw markup: {html}");
    assert!(html.contains("&lt;script&gt;"), "email HTML must escape markup: {html}");
    assert!(html.contains("&amp;"), "email HTML must escape ampersands: {html}");
}

#[tokio::test]
async fn events_flag_gates_delivery_to_test_sink() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let endpoint = format!("{}/notify", server.uri());
    let enabled = s01_events();
    let notification_id = common::seed_custom_channel(&db, &endpoint, &enabled).await;

    let cases = s01_cases();
    let mut delivered_events = Vec::new();
    for event in &enabled {
        let case = cases.iter().find(|c| &c.event == event).expect("a case per event");
        let report = dispatch_event(&db, *event, &case.message).await.unwrap();
        assert_eq!(report.subscribed, 1, "{event} reaches the one test channel");
        assert_eq!(report.delivered, 1, "{event} is delivered to the test sink");
        delivered_events.push(event.as_str().to_owned());
    }

    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), enabled.len(), "one delivery per enabled event");
    let bodies: Vec<String> =
        requests.iter().map(|r| String::from_utf8(r.body.clone()).unwrap()).collect();
    for event in &delivered_events {
        assert!(
            bodies.iter().any(|b| b.contains(event)),
            "a delivered body names its event {event}: {bodies:?}"
        );
    }

    // Disabling every flag stops delivery: nothing is subscribed any more.
    common::set_enabled_events(&db, &notification_id, &[]).await;
    for event in &enabled {
        let case = cases.iter().find(|c| &c.event == event).expect("a case per event");
        let report = dispatch_event(&db, *event, &case.message).await.unwrap();
        assert_eq!(report.subscribed, 0, "{event} with its flag off reaches no channel");
        assert_eq!(report.delivered, 0);
    }
    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), enabled.len(), "no delivery after the flags went off");

    // An unknown event name sends nothing and does not fail the caller.
    notify_named(&db, "no_such_event", NotificationMessage::new("ignored", "must not be sent"))
        .await;
    let requests = server.received_requests().await.expect("wiremock records requests");
    assert_eq!(requests.len(), enabled.len(), "an unknown event sends nothing");
}

#[test]
fn events_new_catalog_messages_render_on_all_channels() {
    // The events added by P13.S04 (NTF-027, NTF-028, NTF-030), rendered on
    // the same twelve channels as the S01 catalog above.
    let window_start = time::OffsetDateTime::from_unix_timestamp(1_765_248_000).unwrap();
    let digest = WeeklyDigest {
        window_start,
        window_end: window_start + time::Duration::days(7),
        deployments: DigestDeploymentsSummary {
            total: 3,
            succeeded: 2,
            failed: 1,
            ..Default::default()
        },
        backups: DigestBackupsSummary::default(),
        alerts: DigestAlertsSummary { opened: 4, currently_open: 1, ..Default::default() },
        servers: DigestServersSummary {
            total: 2,
            reachable: 1,
            unreachable: 1,
            ..Default::default()
        },
    };
    let cases = vec![
        Case {
            event: NotificationEvent::ImageUpdateAvailable,
            message: image_update_message("s04marker-app", "myimage:latest", "sha256:abc123", true),
            marker: "s04marker-app",
        },
        Case {
            event: NotificationEvent::SwarmUnhealthy,
            message: swarm_unhealthy_message("s04marker-server", "2 nodes down", Some(2), Some(1)),
            marker: "s04marker-server",
        },
        Case {
            event: NotificationEvent::SwarmUnhealthy,
            message: swarm_recovered_message("s04marker-server"),
            marker: "s04marker-server",
        },
        Case {
            event: NotificationEvent::VersionMismatch,
            message: version_mismatch_message("s04marker-server", "1.2.0", "1.1.0"),
            marker: "s04marker-server",
        },
        Case {
            event: NotificationEvent::VersionMismatch,
            message: version_matched_message("s04marker-server", "1.2.0"),
            marker: "s04marker-server",
        },
        Case {
            event: NotificationEvent::WeeklyDigest,
            message: weekly_digest_message(&digest),
            marker: "3 total (2 succeeded, 1 failed)",
        },
    ];
    for case in &cases {
        assert!(case.message.body.contains(case.marker), "marker in the body for {}", case.event);
        for (channel, payload) in render_all_channels(&case.message) {
            assert!(
                payload.contains(case.marker),
                "{channel} rendering of {} lost the marker: {payload}",
                case.event
            );
            assert!(
                payload.contains(case.message.title.as_str()),
                "{channel} rendering of {} lost the title: {payload}",
                case.event
            );
        }
    }
}
