//! Shared helpers for the integration tests in this directory: seeding a
//! custom-webhook notification channel row (plus its per-event flags) in the
//! migrated test schema, so fan-out/throttle/alert tests deliver to a fake
//! HTTP sink instead of a real channel.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use oxploy_infra::db::entities::{custom_notification, enums, notification};
use oxploy_notifications::NotificationEvent;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};

/// Set every per-event flag of `active` from `enabled`.
pub fn apply_flags(active: &mut notification::ActiveModel, enabled: &[NotificationEvent]) {
    let on = |event: NotificationEvent| enabled.contains(&event);
    active.app_deploy = Set(on(NotificationEvent::AppDeploy));
    active.app_build_error = Set(on(NotificationEvent::AppBuildError));
    active.database_backup = Set(on(NotificationEvent::DatabaseBackup));
    active.volume_backup = Set(on(NotificationEvent::VolumeBackup));
    active.server_backup = Set(on(NotificationEvent::ServerBackup));
    active.server_restart = Set(on(NotificationEvent::ServerRestart));
    active.docker_cleanup = Set(on(NotificationEvent::DockerCleanup));
    active.server_threshold = Set(on(NotificationEvent::ServerThreshold));
    active.container_status_changed = Set(on(NotificationEvent::ContainerStatusChanged));
    active.restart_limit_reached = Set(on(NotificationEvent::RestartLimitReached));
    active.image_update_available = Set(on(NotificationEvent::ImageUpdateAvailable));
    active.proxy_outdated = Set(on(NotificationEvent::ProxyOutdated));
    active.proxy_down = Set(on(NotificationEvent::ProxyDown));
    active.server_updates_pending = Set(on(NotificationEvent::ServerUpdatesPending));
    active.cloud_provision_failed = Set(on(NotificationEvent::CloudProvisionFailed));
    active.app_unhealthy = Set(on(NotificationEvent::AppUnhealthy));
    active.backup_failed = Set(on(NotificationEvent::BackupFailed));
    active.server_unreachable = Set(on(NotificationEvent::ServerUnreachable));
    active.high_disk_usage = Set(on(NotificationEvent::HighDiskUsage));
    active.certificate_expiring = Set(on(NotificationEvent::CertificateExpiring));
    active.api_token_expiring = Set(on(NotificationEvent::ApiTokenExpiring));
    active.scheduled_task = Set(on(NotificationEvent::ScheduledTask));
    active.swarm_unhealthy = Set(on(NotificationEvent::SwarmUnhealthy));
    active.version_mismatch = Set(on(NotificationEvent::VersionMismatch));
    active.weekly_digest = Set(on(NotificationEvent::WeeklyDigest));
}

/// Insert a custom-webhook channel posting to `endpoint`, with exactly the
/// `enabled` event flags on, and return its notification id.
pub async fn seed_custom_channel(
    db: &DatabaseConnection,
    endpoint: &str,
    enabled: &[NotificationEvent],
) -> String {
    custom_notification::ActiveModel {
        custom_id: Set("custom-test-1".to_owned()),
        endpoint: Set(endpoint.to_owned()),
        headers: Set(None),
    }
    .insert(db)
    .await
    .expect("seed custom channel row");

    let mut active = notification::ActiveModel {
        notification_id: Set("notification-test-1".to_owned()),
        name: Set("test-sink".to_owned()),
        notification_type: Set(enums::NotificationType::Custom),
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
        custom_id: Set(Some("custom-test-1".to_owned())),
        lark_id: Set(None),
        pushover_id: Set(None),
        teams_id: Set(None),
        organization_id: Set("org-test-1".to_owned()),
        ..Default::default()
    };
    apply_flags(&mut active, enabled);
    active.insert(db).await.expect("seed notification row");
    "notification-test-1".to_owned()
}

/// Replace the enabled event flags of an existing notification row.
pub async fn set_enabled_events(
    db: &DatabaseConnection,
    notification_id: &str,
    enabled: &[NotificationEvent],
) {
    let row = notification::Entity::find_by_id(notification_id)
        .one(db)
        .await
        .expect("load notification row")
        .expect("notification row exists");
    let mut active: notification::ActiveModel = row.into();
    apply_flags(&mut active, enabled);
    active.update(db).await.expect("update notification flags");
}
