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
//!
//! A channel credential the API stored sealed is opened where it is used
//! here ([`crate::secrets`]), with the data key of the process; one stored
//! before the sealing, in the clear, is used as it is (P15.S03).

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
        NotificationEvent::BackupFailed => n.backup_failed,
        NotificationEvent::ServerUnreachable => n.server_unreachable,
        NotificationEvent::HighDiskUsage => n.high_disk_usage,
        NotificationEvent::CertificateExpiring => n.certificate_expiring,
        NotificationEvent::ApiTokenExpiring => n.api_token_expiring,
        NotificationEvent::ScheduledTask => n.scheduled_task,
        NotificationEvent::SwarmUnhealthy => n.swarm_unhealthy,
        NotificationEvent::VersionMismatch => n.version_mismatch,
        NotificationEvent::WeeklyDigest => n.weekly_digest,
        NotificationEvent::ObservabilityAlarm => n.observability_alarm,
        NotificationEvent::SecurityAlert => n.security_alert,
    }
}

/// Tell the channels that turned `event` on about `message`.
///
/// This is the function an emitter calls, and it never fails its caller. An
/// event that no channel turned on sends nothing. A channel table that
/// cannot be read, or a channel that cannot be reached, is logged and left
/// behind: a broken channel must not fail the job that raised the event.
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub async fn notify(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: NotificationMessage,
) {
    if let Err(e) = dispatch_event(db, event, &message).await {
        tracing::warn!(event = event.as_str(), error = %e, "notification fan-out failed");
    }
}

/// The same for an event that arrives as its name, from a stored alert or a
/// routing table.
///
/// A name the catalog does not have sends nothing and is logged: an unknown
/// event never fails the caller either.
#[instrument(skip(db, message), fields(event))]
pub async fn notify_named(db: &DatabaseConnection, event: &str, message: NotificationMessage) {
    let Some(known) = NotificationEvent::parse(event) else {
        tracing::debug!(event, "not an event of the catalog: nothing sent");
        return;
    };
    notify(db, known, message).await;
}

/// Dispatch `message` to every channel subscribed to `event` (via per-channel
/// event flags or enabled routing rules) and record the alert in history.
///
/// Best-effort: per-channel delivery failures and alert-history write errors
/// are logged and do not propagate. Only a database read failure while loading
/// channels/routes aborts the fan-out (returns `Err`).
///
/// # Errors
///
/// Returns [`NotificationError`] when the notification or routing tables cannot
/// be read.
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub async fn dispatch_event(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: &NotificationMessage,
) -> Result<FanoutReport, NotificationError> {
    let report = dispatch_event_without_history(db, event, message).await?;
    if let Err(e) = crate::alert_history::record_fanout_event(
        db,
        event,
        message,
        report,
        time::OffsetDateTime::now_utc(),
    )
    .await
    {
        tracing::warn!(
            event = event.as_str(),
            error = %e,
            "failed to record dispatched notification in alert_history"
        );
    }
    Ok(report)
}

/// Dispatch `message` to every channel matching `event` and `message.severity`
/// without writing an `alert_history` row (used by [`crate::throttle`], which
/// manages alert history state transitions directly).
#[instrument(skip(db, message), fields(event = event.as_str()))]
pub(crate) async fn dispatch_event_without_history(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: &NotificationMessage,
) -> Result<FanoutReport, NotificationError> {
    let mut subscribed =
        crate::routing::resolve_target_channels(db, event, message.severity).await?;
    crate::scope::restrict(db, event, message, &mut subscribed).await?;

    let mut report = FanoutReport { subscribed: subscribed.len(), delivered: 0 };

    for n in &subscribed {
        match register_and_send_for_event(db, n, Some(event), message).await {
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
    register_and_send_for_event(db, n, None, message).await
}

/// Build a sender for one notification row and send `message` in the context of
/// `event` (used for per-event Telegram forum topic routing, NTF-026).
///
/// # Errors
///
/// Returns an error if the channel is not configured, or the send fails.
pub async fn register_and_send_for_event(
    db: &DatabaseConnection,
    n: &notification::Model,
    event: Option<NotificationEvent>,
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
            let event_threads = crate::channels::TelegramSender::parse_event_thread_ids(
                row.event_thread_ids.as_ref(),
            );
            let bot_token = crate::secrets::open("telegram", &row.bot_token)?;
            if let Some(ev) = event {
                let effective_thread = event_threads.get(&ev).cloned().or(row.message_thread_id);
                dispatcher.register_telegram(name, bot_token, row.chat_id, effective_thread)?;
            } else {
                dispatcher.register_telegram_with_event_threads(
                    name,
                    bot_token,
                    row.chat_id,
                    row.message_thread_id,
                    event_threads,
                )?;
            }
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
                password: crate::secrets::open("email", &row.password)?,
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
                crate::secrets::open("resend", &row.api_key)?,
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
            let app_token = crate::secrets::open("gotify", &row.app_token)?;
            dispatcher.register_gotify(name, row.server_url, app_token, row.priority)?;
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
                crate::secrets::open_option("ntfy", &row.access_token)?,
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
                crate::secrets::open("pushover", &row.user_key)?,
                crate::secrets::open("pushover", &row.api_token)?,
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

/// Proxy recovered message (NTF-020): the proxy of `server` answers probes
/// again after being down.
#[must_use]
pub fn proxy_recovered_message(server: &str, proxy: &str) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    NotificationMessage::new(
        "Proxy Recovered",
        format!("The proxy on {place} ({proxy}) answers again."),
    )
    .severity(Severity::Info)
    .field("server", server.to_owned())
    .field("event", NotificationEvent::ProxyDown.as_str().to_owned())
    .field("proxy", proxy.to_owned())
    .field("recovered", "true".to_owned())
}

/// Server threshold exceeded message (NTF-008, NTF-019): `metric` on `server`
/// crossed `threshold`.
#[must_use]
pub fn server_threshold_message(
    server: &str,
    metric: &str,
    value: f64,
    threshold: f64,
) -> NotificationMessage {
    NotificationMessage::new(
        format!("Server Alert: {server}"),
        format!("{server}: {metric} is at {value:.1}% (threshold {threshold:.1}%)"),
    )
    .severity(if value >= threshold { Severity::Error } else { Severity::Warn })
    .field("server", server.to_owned())
    .field("metric", metric.to_owned())
    .field("value", format!("{value:.1}"))
    .field("threshold", format!("{threshold:.1}"))
    .field("event", NotificationEvent::ServerThreshold.as_str().to_owned())
}

/// Server threshold recovered message (NTF-020): `metric` on `server` dropped
/// back within `threshold`.
#[must_use]
pub fn server_threshold_recovered_message(
    server: &str,
    metric: &str,
    value: f64,
    threshold: f64,
) -> NotificationMessage {
    NotificationMessage::new(
        format!("Server Alert Recovered: {server}"),
        format!("{server}: {metric} recovered to {value:.1}% (threshold {threshold:.1}%)"),
    )
    .severity(Severity::Info)
    .field("server", server.to_owned())
    .field("metric", metric.to_owned())
    .field("value", format!("{value:.1}"))
    .field("threshold", format!("{threshold:.1}"))
    .field("recovered", "true".to_owned())
    .field("event", NotificationEvent::ServerThreshold.as_str().to_owned())
}

/// Generic recovery message for any alert event whose condition returned to
/// normal (NTF-020).
#[must_use]
pub fn recovery_message(
    event: NotificationEvent,
    resource: &str,
    detail: Option<&str>,
) -> NotificationMessage {
    let suffix = detail.map_or_else(String::new, |d| format!(": {d}"));
    NotificationMessage::new(
        format!("{} Recovered", event.label()),
        format!("\"{resource}\" recovered from {}{suffix}.", event.label()),
    )
    .severity(Severity::Info)
    .field("resource", resource.to_owned())
    .field("recovered", "true".to_owned())
    .field("event", event.as_str().to_owned())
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

/// What changed about the status of a resource, for
/// [`container_status_changed_message`] (NTF-009).
#[derive(Debug, Clone, Copy)]
pub struct StatusChange<'a> {
    /// The kind of the resource as the API names it, such as `application`.
    pub resource_type: &'a str,
    /// The kind of the resource as a person reads it, such as `Application`.
    pub kind: &'a str,
    /// The id of the resource.
    pub resource_id: &'a str,
    /// The name of the resource.
    pub name: &'a str,
    /// The status the resource had.
    pub previous_status: &'a str,
    /// The status it has now.
    pub status: &'a str,
    /// Why it has that status, as a sentence without a full stop.
    pub reason: &'a str,
    /// How bad the new status is.
    pub severity: Severity,
}

/// Status changed message (NTF-009): the live status of a resource went from
/// the status it had to the one it has now.
#[must_use]
pub fn container_status_changed_message(change: StatusChange<'_>) -> NotificationMessage {
    NotificationMessage::new(
        format!("{} {} is {}", change.kind, change.name, change.status),
        format!(
            "{} {} is {} (it was {}): {}.",
            change.kind, change.name, change.status, change.previous_status, change.reason
        ),
    )
    .severity(change.severity)
    .field("resource_type", change.resource_type.to_owned())
    .field("resource_id", change.resource_id.to_owned())
    .field("status", change.status.to_owned())
    .field("previous_status", change.previous_status.to_owned())
    .field("event", NotificationEvent::ContainerStatusChanged.as_str().to_owned())
}

/// Restart limit reached message (NTF-010).
///
/// `kind` `name` restarted itself `restarts` times, the limit of `max_restart`
/// its server sets. Its automatic restarts are off; deploy or start it to run
/// it again.
#[must_use]
pub fn restart_limit_reached_message(
    resource_type: &str,
    kind: &str,
    resource_id: &str,
    name: &str,
    restarts: i32,
    max_restart: i32,
) -> NotificationMessage {
    NotificationMessage::new(
        format!("{kind} {name} stopped: restart limit reached"),
        format!(
            "{kind} {name} restarted {restarts} times on its own, which is the limit of {max_restart}. Its automatic restarts are off; deploy or start it to run it again."
        ),
    )
    .severity(Severity::Error)
    .field("resource_type", resource_type.to_owned())
    .field("resource_id", resource_id.to_owned())
    .field("restart_count", restarts.to_string())
    .field("max_restart_count", max_restart.to_string())
    .field("event", NotificationEvent::RestartLimitReached.as_str().to_owned())
}

/// Backup failed message (NTF-011).
///
/// The backup of `name` did not finish: `error` says why.
#[must_use]
pub fn backup_failed_message(name: &str, error: &str) -> NotificationMessage {
    NotificationMessage::new("Backup Failed", format!("The backup of \"{name}\" failed: {error}"))
        .severity(Severity::Error)
        .field("resource", name.to_owned())
        .field("event", NotificationEvent::BackupFailed.as_str().to_owned())
}

/// Backup missing message (NTF-011).
///
/// No backup of `name` succeeded in the last `expected_within`, longer than
/// its schedule allows. `last_success_at` says when the last one did, where
/// one ever did.
#[must_use]
pub fn backup_missing_message(
    name: &str,
    expected_within: &str,
    last_success_at: Option<&str>,
) -> NotificationMessage {
    let last = last_success_at.map_or_else(
        || " It never made one.".to_owned(),
        |at| format!(" The last one succeeded at {at}."),
    );
    NotificationMessage::new(
        "Backup Missing",
        format!(
            "No backup of \"{name}\" succeeded in the last {expected_within}, longer than its schedule allows.{last}"
        ),
    )
    .severity(Severity::Error)
    .field("resource", name.to_owned())
    .field("expected_within", expected_within.to_owned())
    .field_opt("last_success_at", last_success_at.map(str::to_owned))
    .field("event", NotificationEvent::BackupFailed.as_str().to_owned())
}

/// S3 destination unusable message (BAK-015, NTF-011).
///
/// The destination `name` failed a backup upload or connectivity test and has
/// been marked unusable; it will be re-tested hourly until it recovers.
#[must_use]
pub fn destination_unusable_message(name: &str, error: &str) -> NotificationMessage {
    NotificationMessage::new(
        "S3 Destination Unusable",
        format!(
            "S3 destination \"{name}\" could not be reached and was marked unusable: {error}. It will be re-tested hourly until it recovers."
        ),
    )
    .severity(Severity::Error)
    .field("destination", name.to_owned())
    .field("error", error.to_owned())
    .field("event", NotificationEvent::BackupFailed.as_str().to_owned())
}

/// Server unreachable message (NTF-012).
///
/// The server `server` did not answer its check: `reason` says what the
/// check saw.
#[must_use]
pub fn server_unreachable_message(server: &str, reason: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Server Unreachable",
        format!(
            "The server \"{server}\" did not answer: {reason}. Check that it runs and that this panel can reach it."
        ),
    )
    .severity(Severity::Error)
    .field("server", server.to_owned())
    .field("reason", reason.to_owned())
    .field("event", NotificationEvent::ServerUnreachable.as_str().to_owned())
}

/// Server recovered message (NTF-012): the server answers again.
///
/// `down_for` says how long it was unreachable, where the check knows.
#[must_use]
pub fn server_recovered_message(server: &str, down_for: Option<&str>) -> NotificationMessage {
    let how_long = down_for.map_or_else(String::new, |span| format!(" after {span}"));
    NotificationMessage::new(
        "Server Recovered",
        format!("The server \"{server}\" answers again{how_long}."),
    )
    .severity(Severity::Info)
    .field("server", server.to_owned())
    .field("recovered", "true".to_owned())
    .field_opt("down_for", down_for.map(str::to_owned))
    .field("event", NotificationEvent::ServerUnreachable.as_str().to_owned())
}

/// High disk usage message (NTF-013).
///
/// The disk `disk` of the server `server` is `used_percent` full, over the
/// `threshold_percent` it is watched at. `cleanup` says that a Docker cleanup
/// ran on the server for it.
#[must_use]
pub fn high_disk_usage_message(
    server: &str,
    disk: &str,
    used_percent: u32,
    threshold_percent: u32,
    cleanup: bool,
) -> NotificationMessage {
    let ran = if cleanup { " A Docker cleanup ran on it." } else { "" };
    NotificationMessage::new(
        "High Disk Usage",
        format!(
            "The disk {disk} of the server \"{server}\" is {used_percent}% full, over its threshold of {threshold_percent}%.{ran}"
        ),
    )
    .severity(Severity::Warn)
    .field("server", server.to_owned())
    .field("disk", disk.to_owned())
    .field("used_percent", used_percent.to_string())
    .field("threshold_percent", threshold_percent.to_string())
    .field("cleanup_ran", cleanup.to_string())
    .field("event", NotificationEvent::HighDiskUsage.as_str().to_owned())
}

/// Certificate expiring message (NTF-016).
///
/// The certificate of `domain` on `server` expires on `expires_at`, which is
/// `days_left` days away. `server` is the name of the local host when it is
/// empty.
#[must_use]
pub fn certificate_expiring_message(
    server: &str,
    domain: &str,
    expires_at: &str,
    days_left: u32,
) -> NotificationMessage {
    NotificationMessage::new(
        "Certificate Expiring",
        format!(
            "The certificate of {domain} on {} expires on {expires_at}, in {days_left} day(s).",
            if server.is_empty() { "this server" } else { server }
        ),
    )
    .severity(Severity::Warn)
    .field("server", server.to_owned())
    .field("domain", domain.to_owned())
    .field("expires_at", expires_at.to_owned())
    .field("days_left", days_left.to_string())
    .field("event", NotificationEvent::CertificateExpiring.as_str().to_owned())
}

/// API token expiring message (NTF-017).
///
/// The API token named `token_name` expires on `expires_at`, `days_left` days
/// away. It names the token and never shows it.
#[must_use]
pub fn api_token_expiring_message(
    token_name: &str,
    expires_at: &str,
    days_left: u32,
) -> NotificationMessage {
    NotificationMessage::new(
        "API Token Expiring",
        format!(
            "The API token \"{token_name}\" expires on {expires_at}, in {days_left} day(s). Make a new one before then and move what uses it over."
        ),
    )
    .severity(Severity::Warn)
    .field("token_name", token_name.to_owned())
    .field("expires_at", expires_at.to_owned())
    .field("days_left", days_left.to_string())
    .field("event", NotificationEvent::ApiTokenExpiring.as_str().to_owned())
}

/// Scheduled task success message (NTF-018).
///
/// The scheduled task `name` finished well. `what` says what it ran: its
/// command, or that it ran its script.
#[must_use]
pub fn scheduled_task_success_message(name: &str, what: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Scheduled Task Succeeded",
        format!("The scheduled task \"{name}\" finished well: {what}."),
    )
    .severity(Severity::Info)
    .field("schedule", name.to_owned())
    .field("event", NotificationEvent::ScheduledTask.as_str().to_owned())
}

/// Scheduled task failure message (NTF-018).
///
/// The scheduled task `name` failed running `what`: `error` says how it
/// failed, with the last lines of what it wrote where there are any.
#[must_use]
pub fn scheduled_task_failure_message(name: &str, what: &str, error: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Scheduled Task Failed",
        format!("The scheduled task \"{name}\" failed running {what}:\n{error}"),
    )
    .severity(Severity::Error)
    .field("schedule", name.to_owned())
    .field("event", NotificationEvent::ScheduledTask.as_str().to_owned())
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

/// Swarm unhealthy message (NTF-028): Docker Swarm on `server` has unhealthy
/// nodes, lost manager reachability, or services below desired replicas.
#[must_use]
pub fn swarm_unhealthy_message(
    server: &str,
    detail: &str,
    unhealthy_nodes: Option<usize>,
    unhealthy_services: Option<usize>,
) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    NotificationMessage::new(
        "Swarm Unhealthy",
        format!("Docker Swarm on \"{place}\" is unhealthy: {detail}"),
    )
    .severity(Severity::Error)
    .field("server", place.to_owned())
    .field("detail", detail.to_owned())
    .field_opt("unhealthy_nodes", unhealthy_nodes.map(|n| n.to_string()))
    .field_opt("unhealthy_services", unhealthy_services.map(|n| n.to_string()))
    .field("event", NotificationEvent::SwarmUnhealthy.as_str().to_owned())
}

/// Swarm recovered message (NTF-028, NTF-020): Docker Swarm on `server` is
/// healthy again.
#[must_use]
pub fn swarm_recovered_message(server: &str) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    NotificationMessage::new(
        "Swarm Recovered",
        format!("Docker Swarm on \"{place}\" is healthy again."),
    )
    .severity(Severity::Info)
    .field("server", place.to_owned())
    .field("recovered", "true".to_owned())
    .field("event", NotificationEvent::SwarmUnhealthy.as_str().to_owned())
}

/// Version mismatch message (NTF-028): a server's agent or component reports
/// `actual_version` while the panel runs `expected_version`.
#[must_use]
pub fn version_mismatch_message(
    server: &str,
    expected_version: &str,
    actual_version: &str,
) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    NotificationMessage::new(
        "Version Mismatch",
        format!(
            "Server \"{place}\" reports version {actual_version}, which differs from panel version {expected_version}."
        ),
    )
    .severity(Severity::Warn)
    .field("server", place.to_owned())
    .field("expected_version", expected_version.to_owned())
    .field("actual_version", actual_version.to_owned())
    .field("event", NotificationEvent::VersionMismatch.as_str().to_owned())
}

/// Version mismatch recovered message (NTF-028, NTF-020): server version now
/// matches the panel.
#[must_use]
pub fn version_matched_message(server: &str, version: &str) -> NotificationMessage {
    let place = if server.is_empty() { "this server" } else { server };
    NotificationMessage::new(
        "Version Matched",
        format!("Server \"{place}\" now matches panel version {version}."),
    )
    .severity(Severity::Info)
    .field("server", place.to_owned())
    .field("version", version.to_owned())
    .field("recovered", "true".to_owned())
    .field("event", NotificationEvent::VersionMismatch.as_str().to_owned())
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
            backup_failed: false,
            server_unreachable: false,
            high_disk_usage: false,
            certificate_expiring: false,
            api_token_expiring: false,
            scheduled_task: false,
            swarm_unhealthy: false,
            version_mismatch: false,
            weekly_digest: false,
            observability_alarm: false,
            security_alert: false,
            project_ids: None,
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
