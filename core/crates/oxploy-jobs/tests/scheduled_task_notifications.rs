//! P13.S05 acceptance: a scheduled command that exits 0 and one that exits
//! 1 each reach a test channel with the message of their own result. The
//! run goes through schedule_history start/finish on a migrated Postgres,
//! with the notification delivered to a fake webhook sink.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oxploy_infra::db::entities::enums::{
    NotificationType, ScheduleExecutionStatus, ScheduleType, ShellType,
};
use oxploy_infra::db::entities::{custom_notification, notification, schedule};
use oxploy_jobs::schedule_history::{RunOutput, finish, list, start};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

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

async fn seed_schedule(db: &DatabaseConnection) {
    let now = "2026-12-11T00:00:00Z".to_owned();
    schedule::ActiveModel {
        schedule_id: Set("sched-1".to_owned()),
        name: Set("nightly-check".to_owned()),
        description: Set(None),
        cron_expression: Set("0 3 * * *".to_owned()),
        app_name: Set("nightly-app".to_owned()),
        service_name: Set(None),
        shell_type: Set(ShellType::Sh),
        schedule_type: Set(ScheduleType::LocalServer),
        command: Set("echo checked".to_owned()),
        script: Set(None),
        application_id: Set(None),
        compose_id: Set(None),
        server_id: Set(None),
        organization_id: Set(None),
        enabled: Set(true),
        timezone: Set(None),
        created_at: Set(now.clone()),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed schedule row");
}

async fn seed_sink_channel(db: &DatabaseConnection, endpoint: &str) {
    custom_notification::ActiveModel {
        custom_id: Set("custom-sched-1".to_owned()),
        endpoint: Set(endpoint.to_owned()),
        headers: Set(None),
    }
    .insert(db)
    .await
    .expect("seed custom channel row");

    let off = Set(false);
    notification::ActiveModel {
        notification_id: Set("notif-sched-1".to_owned()),
        name: Set("test-sink".to_owned()),
        app_deploy: off.clone(),
        app_build_error: off.clone(),
        database_backup: off.clone(),
        volume_backup: off.clone(),
        server_restart: off.clone(),
        server_backup: off.clone(),
        docker_cleanup: off.clone(),
        server_threshold: off.clone(),
        container_status_changed: off.clone(),
        restart_limit_reached: off.clone(),
        image_update_available: off.clone(),
        proxy_outdated: off.clone(),
        proxy_down: off.clone(),
        server_updates_pending: off.clone(),
        cloud_provision_failed: off.clone(),
        app_unhealthy: off.clone(),
        backup_failed: off.clone(),
        server_unreachable: off.clone(),
        high_disk_usage: off.clone(),
        certificate_expiring: off.clone(),
        api_token_expiring: off.clone(),
        scheduled_task: Set(true),
        swarm_unhealthy: off.clone(),
        version_mismatch: off.clone(),
        weekly_digest: off,
        observability_alarm: Set(false),
        security_alert: Set(false),
        project_ids: Set(None),
        notification_type: Set(NotificationType::Custom),
        created_at: Set("2026-12-11T00:00:00Z".to_owned()),
        updated_at: Set("2026-12-11T00:00:00Z".to_owned()),
        slack_id: Set(None),
        telegram_id: Set(None),
        discord_id: Set(None),
        email_id: Set(None),
        resend_id: Set(None),
        gotify_id: Set(None),
        ntfy_id: Set(None),
        mattermost_id: Set(None),
        custom_id: Set(Some("custom-sched-1".to_owned())),
        lark_id: Set(None),
        pushover_id: Set(None),
        teams_id: Set(None),
        organization_id: Set("org-test-1".to_owned()),
    }
    .insert(db)
    .await
    .expect("seed notification row");
}

#[tokio::test]
async fn scheduled_task_success_and_failure_reach_test_sink() {
    if oxploy_test_support::skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db().await;
    let server = fake_sink().await;
    seed_schedule(&db).await;
    seed_sink_channel(&db, &format!("{}/notify", server.uri())).await;

    // Exit 0: the success message reaches the sink.
    let run = start(&db, "sched-1").await.expect("start first run");
    let ok = RunOutput {
        stdout: "all good\n".to_owned(),
        stderr: String::new(),
        exit_code: Some(0),
        error: None,
        deployment_id: None,
    };
    finish(&db, &run, Ok(&ok)).await.expect("finish first run");

    // Exit 1: the failure message, with the exit code and the trailing
    // output lines, reaches the sink.
    let run = start(&db, "sched-1").await.expect("start second run");
    let failed = RunOutput {
        stdout: "line one\nline two\nfinal line\n".to_owned(),
        stderr: String::new(),
        exit_code: Some(1),
        error: None,
        deployment_id: None,
    };
    finish(&db, &run, Ok(&failed)).await.expect("finish second run");

    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 2, "one notification per finished run: {bodies:?}");
    assert!(bodies[0].contains("finished well"), "exit 0 sends the success words: {}", bodies[0]);
    assert!(bodies[0].contains("nightly-check"), "the success names the task: {}", bodies[0]);
    assert!(bodies[0].contains("scheduled_task"), "the success names its event: {}", bodies[0]);
    assert!(bodies[1].contains("exit code 1"), "exit 1 is in the failure message: {}", bodies[1]);
    assert!(bodies[1].contains("final line"), "the tail of the output is included: {}", bodies[1]);
    assert!(!bodies[1].contains("finished well"), "the failure is not dressed as success");

    let runs = list(&db, "sched-1").await.expect("list runs");
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().any(|r| r.status == ScheduleExecutionStatus::Success));
    assert!(runs.iter().any(|r| r.status == ScheduleExecutionStatus::Failed));
}
