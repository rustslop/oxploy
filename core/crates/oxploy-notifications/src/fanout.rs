//! Event → channel fan-out service (notifications-git task 1).
//!
//! Maps to: dokploy/packages/server/src/services/notifications.ts
//!
//! Loads every configured notification row, filters it by the per-event
//! boolean flags stored on the `notification` table, builds a sender for
//! the row's linked channel sub-table, and sends the message to every
//! matching channel. Delivery failures are logged and skipped — a broken
//! channel must never fail the deploy/backup/cleanup job that raised the
//! event.

use sea_orm::{DatabaseConnection, EntityTrait};

use tracing::instrument;

use crate::error::NotificationError;
use crate::types::{NotificationChannel, NotificationEvent, NotificationMessage, Severity};

use oxploy_infra::db::entities::{
    custom_notification, discord, email_notification, enums, gotify, lark, mattermost,
    notification, ntfy, pushover, resend, slack, teams, telegram,
};

/// Result of one fan-out dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FanoutReport {
    /// Channels subscribed to the event.
    pub subscribed: usize,
    /// Channels the message was successfully delivered to.
    pub delivered: usize,
}

/// Returns `true` when the notification row has the flag for `event` set.
#[must_use]
pub fn event_enabled(n: &notification::Model, event: NotificationEvent) -> bool {
    match event {
        NotificationEvent::AppDeploy => n.app_deploy,
        NotificationEvent::AppBuildError => n.app_build_error,
        NotificationEvent::DatabaseBackup => n.database_backup,
        NotificationEvent::VolumeBackup => n.volume_backup,
        NotificationEvent::ServerBackup => n.server_backup,
        NotificationEvent::ServerRestart => n.server_restart,
        NotificationEvent::DockerCleanup => n.docker_cleanup,
        NotificationEvent::ServerThreshold => n.server_threshold,
        NotificationEvent::ContainerStatusChanged => n.container_status_changed,
        NotificationEvent::RestartLimitReached => n.restart_limit_reached,
        NotificationEvent::ImageUpdateAvailable => n.image_update_available,
        NotificationEvent::ProxyOutdated => n.proxy_outdated,
        NotificationEvent::ProxyDown => n.proxy_down,
        NotificationEvent::ServerUpdatesPending => n.server_updates_pending,
        NotificationEvent::CloudProvisionFailed => n.cloud_provision_failed,
        NotificationEvent::AppUnhealthy => n.app_unhealthy,
    }
}

/// Dispatch `message` to every channel subscribed to `event`.
///
/// Best-effort: per-channel failures are logged and do not propagate.
/// Only a database read failure aborts the whole fan-out (returns `Err`).
///
/// # Errors
///
/// Returns [`NotificationError`] when the notification table cannot be read.
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub async fn dispatch_event(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: &NotificationMessage,
) -> Result<FanoutReport, NotificationError> {
    let rows = notification::Entity::find().all(db).await.map_err(|e| {
        NotificationError::config("notification", format!("failed to load channels: {e}"))
    })?;

    let subscribed: Vec<&notification::Model> =
        rows.iter().filter(|n| event_enabled(n, event)).collect();

    let mut report = FanoutReport { subscribed: subscribed.len(), delivered: 0 };

    for n in subscribed {
        match register_and_send(db, n, message).await {
            Ok(()) => report.delivered += 1,
            Err(e) => {
                tracing::warn!(
                    notification_id = %n.notification_id,
                    channel = ?n.notification_type,
                    error = %e,
                    "notification fan-out delivery failed"
                );
            }
        }
    }

    if report.subscribed > 0 {
        tracing::info!(
            event = event.as_str(),
            subscribed = report.subscribed,
            delivered = report.delivered,
            "notification fan-out complete"
        );
    }

    Ok(report)
}

/// Build a sender for one notification row and send the message through it.
///
/// Real events and test buttons both use this, so a passing test means real
/// events will arrive.
///
/// # Errors
///
/// Returns an error if the channel is not configured, or the send fails.
pub async fn register_and_send(
    db: &DatabaseConnection,
    n: &notification::Model,
    message: &NotificationMessage,
) -> Result<(), NotificationError> {
    let name = n.name.as_str();
    let mut dispatcher = crate::dispatcher::NotificationDispatcher::new();

    let channel: NotificationChannel = match n.notification_type {
        enums::NotificationType::Slack => {
            let Some(fk) = n.slack_id.as_deref() else {
                return Err(NotificationError::config("slack", "slack channel not linked"));
            };
            let row = slack::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("slack", e.to_string()))?
                .ok_or_else(|| NotificationError::config("slack", "slack config not found"))?;
            dispatcher.register_slack(name, row.webhook_url, row.channel)?;
            NotificationChannel::Slack
        }
        enums::NotificationType::Telegram => {
            let Some(fk) = n.telegram_id.as_deref() else {
                return Err(NotificationError::config("telegram", "telegram channel not linked"));
            };
            let row = telegram::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("telegram", e.to_string()))?
                .ok_or_else(|| {
                    NotificationError::config("telegram", "telegram config not found")
                })?;
            dispatcher.register_telegram(
                name,
                row.bot_token,
                row.chat_id,
                row.message_thread_id,
            )?;
            NotificationChannel::Telegram
        }
        enums::NotificationType::Discord => {
            let Some(fk) = n.discord_id.as_deref() else {
                return Err(NotificationError::config("discord", "discord channel not linked"));
            };
            let row = discord::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("discord", e.to_string()))?
                .ok_or_else(|| NotificationError::config("discord", "discord config not found"))?;
            dispatcher.register_discord(name, row.webhook_url)?;
            NotificationChannel::Discord
        }
        enums::NotificationType::Email => {
            let Some(fk) = n.email_id.as_deref() else {
                return Err(NotificationError::config("email", "email channel not linked"));
            };
            let row = email_notification::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("email", e.to_string()))?
                .ok_or_else(|| NotificationError::config("email", "email config not found"))?;
            let config = crate::channels::EmailConfig {
                smtp_server: row.smtp_server,
                smtp_port: u16::try_from(row.smtp_port).unwrap_or(25),
                username: row.username,
                password: row.password,
                from_address: row.from_address,
                to_addresses: parse_json_addresses(&row.to_addresses),
            };
            dispatcher.register_email(name, config)?;
            NotificationChannel::Email
        }
        enums::NotificationType::Resend => {
            let Some(fk) = n.resend_id.as_deref() else {
                return Err(NotificationError::config("resend", "resend channel not linked"));
            };
            let row = resend::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("resend", e.to_string()))?
                .ok_or_else(|| NotificationError::config("resend", "resend config not found"))?;
            dispatcher.register_resend(
                name,
                row.api_key,
                row.from_address,
                parse_json_addresses(&row.to_addresses),
            )?;
            NotificationChannel::Resend
        }
        enums::NotificationType::Gotify => {
            let Some(fk) = n.gotify_id.as_deref() else {
                return Err(NotificationError::config("gotify", "gotify channel not linked"));
            };
            let row = gotify::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("gotify", e.to_string()))?
                .ok_or_else(|| NotificationError::config("gotify", "gotify config not found"))?;
            dispatcher.register_gotify(name, row.server_url, row.app_token, row.priority)?;
            NotificationChannel::Gotify
        }
        enums::NotificationType::Ntfy => {
            let Some(fk) = n.ntfy_id.as_deref() else {
                return Err(NotificationError::config("ntfy", "ntfy channel not linked"));
            };
            let row = ntfy::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("ntfy", e.to_string()))?
                .ok_or_else(|| NotificationError::config("ntfy", "ntfy config not found"))?;
            dispatcher.register_ntfy(
                name,
                row.server_url,
                row.topic,
                row.access_token,
                row.priority,
            )?;
            NotificationChannel::Ntfy
        }
        enums::NotificationType::Mattermost => {
            let Some(fk) = n.mattermost_id.as_deref() else {
                return Err(NotificationError::config(
                    "mattermost",
                    "mattermost channel not linked",
                ));
            };
            let row = mattermost::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("mattermost", e.to_string()))?
                .ok_or_else(|| {
                    NotificationError::config("mattermost", "mattermost config not found")
                })?;
            dispatcher.register_mattermost_with_identity(
                name,
                row.webhook_url,
                row.channel,
                row.username,
            )?;
            NotificationChannel::Mattermost
        }
        enums::NotificationType::Lark => {
            let Some(fk) = n.lark_id.as_deref() else {
                return Err(NotificationError::config("lark", "lark channel not linked"));
            };
            let row = lark::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("lark", e.to_string()))?
                .ok_or_else(|| NotificationError::config("lark", "lark config not found"))?;
            dispatcher.register_lark(name, row.webhook_url)?;
            NotificationChannel::Lark
        }
        enums::NotificationType::Teams => {
            let Some(fk) = n.teams_id.as_deref() else {
                return Err(NotificationError::config("teams", "teams channel not linked"));
            };
            let row = teams::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("teams", e.to_string()))?
                .ok_or_else(|| NotificationError::config("teams", "teams config not found"))?;
            dispatcher.register_teams(name, row.webhook_url)?;
            NotificationChannel::Teams
        }
        enums::NotificationType::Pushover => {
            let Some(fk) = n.pushover_id.as_deref() else {
                return Err(NotificationError::config("pushover", "pushover channel not linked"));
            };
            let row = pushover::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("pushover", e.to_string()))?
                .ok_or_else(|| {
                    NotificationError::config("pushover", "pushover config not found")
                })?;
            dispatcher.register_pushover(
                name,
                row.user_key,
                row.api_token,
                row.priority,
                row.retry,
                row.expire,
            )?;
            NotificationChannel::Pushover
        }
        enums::NotificationType::Custom => {
            let Some(fk) = n.custom_id.as_deref() else {
                return Err(NotificationError::config("custom", "custom channel not linked"));
            };
            let row = custom_notification::Entity::find_by_id(fk)
                .one(db)
                .await
                .map_err(|e| NotificationError::config("custom", e.to_string()))?
                .ok_or_else(|| NotificationError::config("custom", "custom config not found"))?;
            let headers = row.headers.as_ref().and_then(|h| h.as_object()).map_or_default(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            });
            dispatcher.register_webhook(name, row.endpoint, headers)?;
            NotificationChannel::Webhook
        }
    };

    dispatcher.send_to(channel, name, message).await
}

/// Parse an address list stored as either a JSON array or a comma string.
fn parse_json_addresses(value: &serde_json::Value) -> Vec<String> {
    if let serde_json::Value::Array(arr) = value {
        arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
    } else if let Some(s) = value.as_str() {
        s.split(',').map(|s| s.trim().to_string()).collect()
    } else {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Message builders (notifications-git task 1; mirror upstream
// utils/notifications/*.ts payloads)
// ---------------------------------------------------------------------------

/// Deploy/build success message (`build-success.ts`).
#[must_use]
pub fn app_deploy_message(app_name: &str, image: Option<&str>) -> NotificationMessage {
    NotificationMessage::new(
        "App Deploy",
        format!("Application \"{app_name}\" deployed successfully"),
    )
    .severity(Severity::Info)
    .field("app", app_name.to_owned())
    .field("event", NotificationEvent::AppDeploy.as_str().to_owned())
    .field_opt("image", image.map(str::to_owned))
}

/// Deploy/build failure message (`build-error.ts`).
#[must_use]
pub fn app_build_error_message(app_name: &str, error: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Build Error",
        format!("Application \"{app_name}\" failed to deploy:\n{error}"),
    )
    .severity(Severity::Error)
    .field("app", app_name.to_owned())
    .field("event", NotificationEvent::AppBuildError.as_str().to_owned())
}

/// Image update message (NTF-027): the tag of an application's image points
/// at a new digest. `redeploying` says whether a deploy was put on the queue
/// for it.
#[must_use]
pub fn image_update_message(
    app_name: &str,
    image: &str,
    digest: &str,
    redeploying: bool,
) -> NotificationMessage {
    let action = if redeploying { "Redeploying it now." } else { "Automatic redeploy is off." };
    NotificationMessage::new(
        "Image Update",
        format!(
            "A newer image exists for application \"{app_name}\" ({image}): {digest}. {action}"
        ),
    )
    .severity(Severity::Info)
    .field("app", app_name.to_owned())
    .field("event", NotificationEvent::ImageUpdateAvailable.as_str().to_owned())
    .field("image", image.to_owned())
    .field("digest", digest.to_owned())
}

/// Proxy outdated message (PRX-011): the proxy of `server` runs `current`,
/// and `recommended` is the version to upgrade to. `server` is the name of
/// the local host when it is empty.
#[must_use]
pub fn proxy_outdated_message(
    server: &str,
    current: &str,
    recommended: &str,
) -> NotificationMessage {
    NotificationMessage::new(
        "Proxy Outdated",
        format!(
            "The proxy on {} runs Traefik {} and {} is recommended. Upgrade it from the server's proxy page.",
            if server.is_empty() { "this server" } else { server },
            current,
            recommended
        ),
    )
    .severity(Severity::Warn)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ProxyOutdated.as_str().to_owned())
    .field("current", current.to_owned())
    .field("recommended", recommended.to_owned())
}

/// Proxy down message (PRX-019).
///
/// The proxy of `server` did not answer for `failures` probes in a row, each
/// for `reason`. The watchdog restarted its container, or `restart_error`
/// says why it could not. `server` is the name of the local host when it is
/// empty.
#[must_use]
pub fn proxy_down_message(
    server: &str,
    proxy: &str,
    failures: u32,
    reason: &str,
    restart_error: Option<&str>,
) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    let what_next = restart_error.map_or_else(
        || {
            "The watchdog restarted its container; look at its logs if it does not answer again."
                .to_owned()
        },
        |error| format!("The watchdog could not restart it ({error}): start the proxy yourself."),
    );
    NotificationMessage::new(
        "Proxy Down",
        format!(
            "The proxy on {place} ({proxy}) did not answer {failures} probes in a row: {reason}. {what_next}"
        ),
    )
    .severity(Severity::Error)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ProxyDown.as_str().to_owned())
    .field("proxy", proxy.to_owned())
    .field_opt("restart_error", restart_error.map(str::to_owned))
}

/// Proxy restart message (PRX-019).
///
/// Docker restarted the proxy container of `server` on its own since the last
/// probe, `count` times in all, so it stopped or was killed. `server` is the
/// name of the local host when it is empty.
#[must_use]
pub fn proxy_restarted_message(server: &str, proxy: &str, count: i64) -> NotificationMessage {
    NotificationMessage::new(
        "Proxy Restarted",
        format!(
            "Docker restarted the proxy on {} ({proxy}) on its own: it has done so {count} time(s) since it was created. It answers again; nothing was done.",
            if server.is_empty() { "this server" } else { server }
        ),
    )
    .severity(Severity::Warn)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ProxyDown.as_str().to_owned())
    .field("proxy", proxy.to_owned())
    .field("restart_count", count.to_string())
}

/// Server updates pending message (SRV-010).
///
/// The daily check found `total` updates waiting on `server`, `security` of
/// them from a security repository, and the server asks for a reboot where
/// `reboot_required` is set. Sent when that number changes, not on every
/// check that finds the same updates.
#[must_use]
pub fn server_updates_pending_message(
    server: &str,
    total: usize,
    security: usize,
    reboot_required: bool,
) -> NotificationMessage {
    let reboot =
        if reboot_required { " The server asks for a reboot to finish an update." } else { "" };
    NotificationMessage::new(
        "Server Updates",
        format!("{total} update(s) are waiting on {server}, {security} of them from a security repository.{reboot}"),
    )
    .severity(Severity::Warn)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ServerUpdatesPending.as_str().to_owned())
    .field("total_updates", total.to_string())
    .field("security_updates", security.to_string())
    .field("reboot_required", reboot_required.to_string())
}

/// Server patch check failed message (SRV-010).
///
/// The check of the updates waiting on `server` could not be run for
/// `reason`. Sent when a check starts failing, not on every run after that.
#[must_use]
pub fn server_patch_check_failed_message(server: &str, reason: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Server Updates Check Failed",
        format!("The updates waiting on {server} could not be checked: {reason}"),
    )
    .severity(Severity::Error)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ServerUpdatesPending.as_str().to_owned())
    .field("reason", reason.to_owned())
}

/// Cloud provision failed message (CLD-007).
///
/// Making `server` a server of Oxploy failed for `reason`. `billed` says
/// that the server exists at the provider and is billed until someone
/// deletes it, which Oxploy never does without being asked to.
#[must_use]
pub fn cloud_provision_failed_message(
    server: &str,
    reason: &str,
    billed: bool,
) -> NotificationMessage {
    let kept = if billed {
        " The server exists at the provider and is billed until it is deleted: delete it from          Oxploy, saying that it is to be deleted there too, or start its provisioning again."
    } else {
        " No server was created at the provider."
    };
    NotificationMessage::new(
        "Cloud Server Not Ready",
        format!("The server \"{server}\" could not be made ready: {reason}.{kept}"),
    )
    .severity(Severity::Error)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::CloudProvisionFailed.as_str().to_owned())
    .field("reason", reason.to_owned())
    .field("billed", billed.to_string())
}

/// Application restarted message (OBS-023).
///
/// The health monitor restarted the application `app` on `server` after
/// `failures` checks in a row failed; it is restart number `restart` of the
/// `max_restarts` the policy allows. `restart_error` says why the restart
/// failed, where it did: the channels are told either way.
#[must_use]
pub fn app_restarted_message(
    app: &str,
    server: &str,
    failures: i32,
    restart: i32,
    max_restarts: i32,
    restart_error: Option<&str>,
) -> NotificationMessage {
    let mut message = NotificationMessage::new(
        "Application Restarted",
        format!(
            "The health monitor restarted \"{app}\" on {server}: {failures} checks in a row failed. Restart {restart} of {max_restarts}."
        ),
    )
    .severity(Severity::Warn)
    .field("app", app.to_owned())
    .field("server", server.to_owned())
    .field("event", NotificationEvent::AppUnhealthy.as_str().to_owned())
    .field("failures", failures.to_string())
    .field("restart", restart.to_string())
    .field("max_restarts", max_restarts.to_string());
    if let Some(error) = restart_error {
        message = message.field("restart_error", error.to_owned());
    }
    message
}

/// Application restart limit message (OBS-023).
///
/// The application `app` on `server` keeps failing after the monitor
/// restarted it `restarts` times, the limit of its policy: the monitor
/// stops restarting it until it answers again.
#[must_use]
pub fn app_restart_limit_message(
    app: &str,
    server: &str,
    failures: i32,
    restarts: i32,
) -> NotificationMessage {
    NotificationMessage::new(
        "Application Still Unhealthy",
        format!(
            "The health monitor will not restart \"{app}\" on {server} again: {failures} checks in a row failed after {restarts} restart(s), the limit of its policy. It is restarted again only after it answers."
        ),
    )
    .severity(Severity::Error)
    .field("app", app.to_owned())
    .field("server", server.to_owned())
    .field("event", NotificationEvent::AppUnhealthy.as_str().to_owned())
    .field("failures", failures.to_string())
    .field("restarts", restarts.to_string())
}

/// Database backup completion message (`database-backup.ts`).
#[must_use]
pub fn database_backup_message(
    app_name: &str,
    s3_key: &str,
    size_bytes: u64,
) -> NotificationMessage {
    NotificationMessage::new(
        "Database Backup",
        format!("Database backup for \"{app_name}\" completed ({s3_key}, {size_bytes} bytes)"),
    )
    .severity(Severity::Info)
    .field("app", app_name.to_owned())
    .field("event", NotificationEvent::DatabaseBackup.as_str().to_owned())
}

/// Compose volume backup completion message (`volume-backup.ts`).
#[must_use]
pub fn volume_backup_message(app_name: &str, s3_key: &str, size_bytes: u64) -> NotificationMessage {
    NotificationMessage::new(
        "Volume Backup",
        format!("Volume backup for \"{app_name}\" completed ({s3_key}, {size_bytes} bytes)"),
    )
    .severity(Severity::Info)
    .field("app", app_name.to_owned())
    .field("event", NotificationEvent::VolumeBackup.as_str().to_owned())
}

/// Web-server (dokploy) backup completion message (`dokploy-backup.ts`).
#[must_use]
pub fn server_backup_message(s3_key: &str, size_bytes: u64) -> NotificationMessage {
    NotificationMessage::new(
        "Server Backup",
        format!("Oxploy instance backup completed ({s3_key}, {size_bytes} bytes)"),
    )
    .severity(Severity::Info)
    .field("event", NotificationEvent::ServerBackup.as_str().to_owned())
}

/// Docker cleanup completion message (`docker-cleanup.ts`).
#[must_use]
pub fn docker_cleanup_message(
    containers_removed: usize,
    images_removed: usize,
    bytes_freed: u64,
) -> NotificationMessage {
    NotificationMessage::new(
        "Docker Cleanup",
        format!(
            "Docker cleanup removed {containers_removed} container(s) and {images_removed} image(s), \
             freeing {bytes_freed} bytes"
        ),
    )
    .severity(Severity::Info)
    .field("event", NotificationEvent::DockerCleanup.as_str().to_owned())
}

/// Server restart message (`dokploy-restart.ts`).
#[must_use]
pub fn server_restart_message() -> NotificationMessage {
    NotificationMessage::new("Server Restart", "The Oxploy web server has restarted")
        .severity(Severity::Info)
        .field("event", NotificationEvent::ServerRestart.as_str().to_owned())
}

impl NotificationMessage {
    /// Add a field only when `value` is `Some`.
    fn field_opt(mut self, key: &str, value: Option<String>) -> Self {
        if let Some(v) = value {
            self.fields.insert(key.to_owned(), v);
        }
        self
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn notification_row() -> notification::Model {
        notification::Model {
            notification_id: "n1".into(),
            name: "ops".into(),
            app_deploy: true,
            app_build_error: false,
            database_backup: true,
            volume_backup: false,
            server_restart: true,
            server_backup: false,
            docker_cleanup: false,
            server_threshold: false,
            container_status_changed: false,
            restart_limit_reached: false,
            image_update_available: false,
            proxy_outdated: false,
            proxy_down: false,
            server_updates_pending: false,
            cloud_provision_failed: false,
            app_unhealthy: false,
            notification_type: enums::NotificationType::Slack,
            created_at: String::new(),
            updated_at: String::new(),
            slack_id: None,
            telegram_id: None,
            discord_id: None,
            email_id: None,
            resend_id: None,
            gotify_id: None,
            ntfy_id: None,
            mattermost_id: None,
            custom_id: None,
            lark_id: None,
            pushover_id: None,
            teams_id: None,
            organization_id: "org1".into(),
        }
    }

    #[test]
    fn event_enabled_maps_every_flag() {
        let row = notification_row();
        assert!(event_enabled(&row, NotificationEvent::AppDeploy));
        assert!(!event_enabled(&row, NotificationEvent::AppBuildError));
        assert!(event_enabled(&row, NotificationEvent::DatabaseBackup));
        assert!(!event_enabled(&row, NotificationEvent::VolumeBackup));
        assert!(!event_enabled(&row, NotificationEvent::ServerBackup));
        assert!(event_enabled(&row, NotificationEvent::ServerRestart));
        assert!(!event_enabled(&row, NotificationEvent::DockerCleanup));
        assert!(!event_enabled(&row, NotificationEvent::ServerThreshold));
    }

    #[test]
    fn app_deploy_message_fields() {
        let msg = app_deploy_message("web", Some("img:1"));
        assert_eq!(msg.title, "App Deploy");
        assert_eq!(msg.severity, Severity::Info);
        assert_eq!(msg.fields.get("app").unwrap(), "web");
        assert_eq!(msg.fields.get("event").unwrap(), "app_deploy");
        assert_eq!(msg.fields.get("image").unwrap(), "img:1");
    }

    #[test]
    fn app_build_error_message_is_error_severity() {
        let msg = app_build_error_message("web", "boom");
        assert_eq!(msg.severity, Severity::Error);
        assert_eq!(msg.fields.get("event").unwrap(), "app_build_error");
        assert!(msg.body.contains("boom"));
    }

    #[test]
    fn backup_messages_carry_event_and_key() {
        let db = database_backup_message("pg", "backups/pg/x.dump", 42);
        assert_eq!(db.fields.get("event").unwrap(), "database_backup");
        assert!(db.body.contains("x.dump"));

        let vol = volume_backup_message("compose", "vols.tar", 7);
        assert_eq!(vol.fields.get("event").unwrap(), "volume_backup");

        let srv = server_backup_message("srv.dump", 9);
        assert_eq!(srv.fields.get("event").unwrap(), "server_backup");
    }

    #[test]
    fn cleanup_and_restart_messages() {
        let c = docker_cleanup_message(1, 2, 3);
        assert_eq!(c.fields.get("event").unwrap(), "docker_cleanup");
        assert!(c.body.contains("1 container"));

        let r = server_restart_message();
        assert_eq!(r.fields.get("event").unwrap(), "server_restart");
    }

    #[test]
    fn parse_json_addresses_array_and_string() {
        let arr = serde_json::json!(["a@x.com", "b@x.com"]);
        assert_eq!(parse_json_addresses(&arr).len(), 2);
        let s = serde_json::json!("a@x.com, b@x.com");
        assert_eq!(parse_json_addresses(&s), vec!["a@x.com", "b@x.com"]);
        assert_eq!(parse_json_addresses(&serde_json::Value::Null), [] as [std::string::String; 0]);
    }
}
