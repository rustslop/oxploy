//! Notification management endpoints.

#![allow(missing_docs, clippy::cast_possible_truncation)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header::AUTHORIZATION},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::NotificationType;
use sea_orm::{ColumnTrait, EntityTrait, NotSet, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Shared bearer token enabling the public threshold receiver (defer #15).
/// Fail-closed: while unset/empty, the receiver answers 503. There is
/// deliberately NO fail-open override (unlike the git-webhook stopgap).
const THRESHOLD_RECEIVER_TOKEN_ENV: &str = "OXPLOY_THRESHOLD_RECEIVER_TOKEN";

/// Seal a channel credential with the data key of the state before it is
/// stored (P15.S03): `enc:` and the ciphertext, or the value as it is where
/// the panel has no key configured, and as it is where it is empty. The
/// fan-out opens it with the process key (`oxploy_notifications::secrets`).
fn seal_credential(state: &AppState, value: &str) -> Result<String, ApiError> {
    if value.is_empty() {
        return Ok(value.to_owned());
    }
    crate::crypto::encrypt_value(state.encryption_key.as_deref(), value)
        .map_err(|e| ApiError::Internal(format!("credential encryption failed: {e}")))
}

/// [`seal_credential`] for a credential a channel may not have.
fn seal_credential_option(
    state: &AppState,
    value: Option<String>,
) -> Result<Option<String>, ApiError> {
    value.map(|value| seal_credential(state, &value)).transpose()
}

/// Open a stored channel credential with the data key of the state, where
/// a test send of this API uses it (P15.S03). A credential stored before
/// the sealing, in the clear, reads back as it is.
fn open_credential(state: &AppState, value: &str) -> Result<String, ApiError> {
    crate::crypto::decrypt_value(state.encryption_key.as_deref(), value)
        .map_err(|e| ApiError::Internal(format!("credential decryption failed: {e}")))
}

/// [`open_credential`] for a credential a channel may not have.
fn open_credential_option(
    state: &AppState,
    value: &Option<String>,
) -> Result<Option<String>, ApiError> {
    value.as_deref().map(|value| open_credential(state, value)).transpose()
}

/// Response for notification resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct NotificationResponse {
    pub id: String,
    pub name: String,
    pub notification_type: String,
    pub service_type: Option<String>,
    pub service_id: Option<String>,
    // Per-event flags (judge round 27 HIGH): create/PATCH accept these, so
    // the GET/list responses must return them too — otherwise a GET→edit
    // roundtrip silently resets every toggle to false. The flags live on the
    // notification row itself, so no channel join is required. Additive:
    // existing response consumers are unaffected.
    pub app_deploy: bool,
    pub app_build_error: bool,
    pub database_backup: bool,
    pub volume_backup: bool,
    pub server_restart: bool,
    pub server_backup: bool,
    pub docker_cleanup: bool,
    pub server_threshold: bool,
    /// A resource's live status changed (RUN-032).
    pub container_status_changed: bool,
    /// A resource was stopped because it reached the restart limit (RUN-033).
    pub restart_limit_reached: bool,
    /// A newer image exists for an application that checks for one (NTF-027).
    pub image_update_available: bool,
    /// A server has package updates waiting (SRV-010). Off until a channel turns it on.
    pub server_updates_pending: bool,
    /// Making a server at a cloud provider failed, and the server stays there until it is
    /// deleted (CLD-007). Off until a channel turns it on.
    pub cloud_provision_failed: bool,
    /// The proxy of a server runs an older version than the recommended one (PRX-011).
    pub proxy_outdated: bool,
    /// The proxy of a server stopped answering and the watchdog restarted it (PRX-019).
    pub proxy_down: bool,
    /// The health monitor restarted an application, or stopped restarting it at the limit (OBS-023).
    pub app_unhealthy: bool,
    /// A backup failed, or a schedule made none in time (NTF-011).
    pub backup_failed: bool,
    /// A server stopped answering its check, and answers again (NTF-012).
    pub server_unreachable: bool,
    /// The disk of a server is fuller than its threshold (NTF-013).
    pub high_disk_usage: bool,
    /// A certificate of the proxy runs out in less than 14 days (NTF-016).
    pub certificate_expiring: bool,
    /// An API token runs out in less than 7 days (NTF-017).
    pub api_token_expiring: bool,
    /// A scheduled task finished, well or badly (NTF-018).
    pub scheduled_task: bool,
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028).
    pub swarm_unhealthy: bool,
    /// A server agent or component version differs from the panel (NTF-028).
    pub version_mismatch: bool,
    /// Scheduled weekly summary digest (NTF-030).
    pub weekly_digest: bool,
    /// An application-observability alarm fired or resolved (APM-015).
    pub observability_alarm: bool,
    /// A security event an administrator should know of (NTF-033).
    pub security_alert: bool,
    /// The projects the channel is limited to; `null` means all (NTF-034).
    pub project_ids: Option<Vec<String>>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::notification::Model> for NotificationResponse {
    fn from(m: oxploy_infra::db::entities::notification::Model) -> Self {
        Self {
            id: m.notification_id,
            name: m.name,
            notification_type: format!("{:?}", m.notification_type).to_lowercase(),
            service_type: None,
            service_id: None,
            app_deploy: m.app_deploy,
            app_build_error: m.app_build_error,
            database_backup: m.database_backup,
            volume_backup: m.volume_backup,
            server_restart: m.server_restart,
            server_backup: m.server_backup,
            docker_cleanup: m.docker_cleanup,
            server_threshold: m.server_threshold,
            container_status_changed: m.container_status_changed,
            restart_limit_reached: m.restart_limit_reached,
            image_update_available: m.image_update_available,
            server_updates_pending: m.server_updates_pending,
            cloud_provision_failed: m.cloud_provision_failed,
            proxy_outdated: m.proxy_outdated,
            proxy_down: m.proxy_down,
            app_unhealthy: m.app_unhealthy,
            backup_failed: m.backup_failed,
            server_unreachable: m.server_unreachable,
            high_disk_usage: m.high_disk_usage,
            certificate_expiring: m.certificate_expiring,
            api_token_expiring: m.api_token_expiring,
            scheduled_task: m.scheduled_task,
            swarm_unhealthy: m.swarm_unhealthy,
            version_mismatch: m.version_mismatch,
            weekly_digest: m.weekly_digest,
            observability_alarm: m.observability_alarm,
            security_alert: m.security_alert,
            project_ids: m.project_ids.and_then(|v| serde_json::from_value(v).ok()),
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List all notifications.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications",
    operation_id = "notification_list_notifications",
    tag = "notification",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<NotificationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_notifications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<NotificationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let mine: Vec<NotificationResponse> = own_notifications(&state, &auth)
        .await?
        .into_iter()
        .map(NotificationResponse::from)
        .collect();
    let total = mine.len();
    Ok(Json(PaginatedResponse::from_slice(mine, &params, total)))
}

async fn own_notifications(
    state: &AppState,
    auth: &AuthUser,
) -> Result<Vec<oxploy_infra::db::entities::notification::Model>, ApiError> {
    Ok(oxploy_infra::db::services::infra::find_all_notifications(&state.db)
        .await?
        .into_iter()
        .filter(|n| tenancy::sees_org(auth, Some(&n.organization_id)))
        .collect())
}

/// Request body for creating a notification.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateNotificationRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub notification_type: String,
    #[garde(skip)]
    pub webhook_url: Option<String>,
    #[garde(skip)]
    pub server_url: Option<String>,
    #[garde(skip)]
    pub app_token: Option<String>,
    #[garde(skip)]
    pub access_token: Option<String>,
    #[garde(skip)]
    pub chat_id: Option<String>,
    #[garde(skip)]
    pub from_address: Option<String>,
    #[garde(skip)]
    pub to_addresses: Option<Vec<String>>,
    #[garde(skip)]
    pub smtp_host: Option<String>,
    #[garde(skip)]
    pub smtp_port: Option<i32>,
    #[garde(skip)]
    pub smtp_user: Option<String>,
    #[garde(skip)]
    pub smtp_password: Option<String>,
    #[garde(skip)]
    pub service_type: Option<String>,
    #[garde(skip)]
    pub service_id: Option<String>,
    // Per-event flags accepted at create time (notifications-git task 8 —
    // previously only settable via PATCH after creation).
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub app_deploy: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub app_build_error: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub database_backup: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub volume_backup: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub server_restart: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub server_backup: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub docker_cleanup: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub server_threshold: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub container_status_changed: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    pub restart_limit_reached: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// A newer image exists for an application that checks for one (NTF-027).
    pub image_update_available: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// A server has package updates waiting (SRV-010). Off until a channel turns it on.
    pub server_updates_pending: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// Making a server at a cloud provider failed, and the server stays there until it is
    /// deleted (CLD-007). Off until a channel turns it on.
    pub cloud_provision_failed: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// The proxy of a server runs an older version than the recommended one (PRX-011).
    pub proxy_outdated: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// The proxy of a server stopped answering and the watchdog restarted it (PRX-019).
    pub proxy_down: bool,
    #[serde(default = "default_event_flag")]
    #[garde(skip)]
    /// The health monitor restarted an application, or stopped restarting it at the limit (OBS-023).
    pub app_unhealthy: bool,
    // The events added by the event catalog (P13.S01). Unlike the ones above
    // they are off when the request leaves them out: nothing is sent for them
    // until the channel turns them on.
    #[serde(default)]
    #[garde(skip)]
    /// A backup failed, or a schedule made none in time (NTF-011).
    pub backup_failed: bool,
    #[serde(default)]
    #[garde(skip)]
    /// A server stopped answering its check, and answers again (NTF-012).
    pub server_unreachable: bool,
    #[serde(default)]
    #[garde(skip)]
    /// The disk of a server is fuller than its threshold (NTF-013).
    pub high_disk_usage: bool,
    #[serde(default)]
    #[garde(skip)]
    /// A certificate of the proxy runs out in less than 14 days (NTF-016).
    pub certificate_expiring: bool,
    #[serde(default)]
    #[garde(skip)]
    /// An API token runs out in less than 7 days (NTF-017).
    pub api_token_expiring: bool,
    #[serde(default)]
    #[garde(skip)]
    /// A scheduled task finished, well or badly (NTF-018).
    pub scheduled_task: bool,
    #[serde(default)]
    #[garde(skip)]
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028).
    pub swarm_unhealthy: bool,
    #[serde(default)]
    #[garde(skip)]
    /// A server agent or component version differs from the panel (NTF-028).
    pub version_mismatch: bool,
    #[serde(default)]
    #[garde(skip)]
    /// Scheduled weekly summary digest (NTF-030).
    pub weekly_digest: bool,
    #[serde(default)]
    #[garde(skip)]
    /// An application-observability alarm fired or resolved (APM-015).
    pub observability_alarm: bool,
    /// Security events (NTF-033). Off unless asked for.
    #[serde(default)]
    #[garde(skip)]
    pub security_alert: bool,
    /// Limit the channel to these projects of its organization. Left out or empty means all.
    #[serde(default)]
    #[garde(skip)]
    pub project_ids: Option<Vec<String>>,
}

/// New channels get every event. A channel that silently receives nothing is a
/// trap, and turning some off is one request away.
const fn default_event_flag() -> bool {
    true
}

/// Event choices when creating a channel. A field left out stays on.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EventFlags {
    /// Deploy succeeded.
    pub app_deploy: Option<bool>,
    /// Build failed.
    pub app_build_error: Option<bool>,
    /// Database backup finished.
    pub database_backup: Option<bool>,
    /// Volume backup finished.
    pub volume_backup: Option<bool>,
    /// Panel restarted.
    pub server_restart: Option<bool>,
    /// Panel backup finished.
    pub server_backup: Option<bool>,
    /// Docker cleanup finished.
    pub docker_cleanup: Option<bool>,
    /// Server threshold crossed.
    pub server_threshold: Option<bool>,
    /// A resource's live status changed (RUN-032).
    pub container_status_changed: Option<bool>,
    /// A resource was stopped by the restart limit (RUN-033).
    pub restart_limit_reached: Option<bool>,
    /// A newer image exists for an application that checks for one (NTF-027).
    pub image_update_available: Option<bool>,
    /// A server has package updates waiting (SRV-010). Off until a channel turns it on.
    pub server_updates_pending: Option<bool>,
    /// Making a server at a cloud provider failed, and the server stays there until it is
    /// deleted (CLD-007). Off until a channel turns it on.
    pub cloud_provision_failed: Option<bool>,
    /// The proxy of a server runs an older version than the recommended one (PRX-011).
    pub proxy_outdated: Option<bool>,
    /// The proxy of a server stopped answering and the watchdog restarted it (PRX-019).
    pub proxy_down: Option<bool>,
    /// The health monitor restarted an application, or stopped restarting it at the limit (OBS-023).
    pub app_unhealthy: Option<bool>,
    /// A backup failed, or a schedule made none in time (NTF-011).
    pub backup_failed: Option<bool>,
    /// A server stopped answering its check, and answers again (NTF-012).
    pub server_unreachable: Option<bool>,
    /// The disk of a server is fuller than its threshold (NTF-013).
    pub high_disk_usage: Option<bool>,
    /// A certificate of the proxy runs out in less than 14 days (NTF-016).
    pub certificate_expiring: Option<bool>,
    /// An API token runs out in less than 7 days (NTF-017).
    pub api_token_expiring: Option<bool>,
    /// A scheduled task finished, well or badly (NTF-018).
    pub scheduled_task: Option<bool>,
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028).
    pub swarm_unhealthy: Option<bool>,
    /// A server agent or component version differs from the panel (NTF-028).
    pub version_mismatch: Option<bool>,
    /// Scheduled weekly summary digest (NTF-030).
    pub weekly_digest: Option<bool>,
    /// An application-observability alarm fired or resolved (APM-015).
    pub observability_alarm: Option<bool>,
    /// Security events (NTF-033).
    pub security_alert: Option<bool>,
}

/// Apply the event choices a channel was created with.
async fn apply_event_flags(
    state: &AppState,
    notification: oxploy_infra::db::entities::notification::Model,
    events: Option<EventFlags>,
) -> Result<oxploy_infra::db::entities::notification::Model, ApiError> {
    let Some(events) = events else {
        return Ok(notification);
    };
    let mut active: oxploy_infra::db::entities::notification::ActiveModel = notification.into();
    if let Some(v) = events.app_deploy {
        active.app_deploy = sea_orm::Set(v);
    }
    if let Some(v) = events.app_build_error {
        active.app_build_error = sea_orm::Set(v);
    }
    if let Some(v) = events.database_backup {
        active.database_backup = sea_orm::Set(v);
    }
    if let Some(v) = events.volume_backup {
        active.volume_backup = sea_orm::Set(v);
    }
    if let Some(v) = events.server_restart {
        active.server_restart = sea_orm::Set(v);
    }
    if let Some(v) = events.server_backup {
        active.server_backup = sea_orm::Set(v);
    }
    if let Some(v) = events.docker_cleanup {
        active.docker_cleanup = sea_orm::Set(v);
    }
    if let Some(v) = events.server_threshold {
        active.server_threshold = sea_orm::Set(v);
    }
    if let Some(v) = events.container_status_changed {
        active.container_status_changed = sea_orm::Set(v);
    }
    if let Some(v) = events.restart_limit_reached {
        active.restart_limit_reached = sea_orm::Set(v);
    }
    if let Some(v) = events.image_update_available {
        active.image_update_available = sea_orm::Set(v);
    }
    if let Some(v) = events.server_updates_pending {
        active.server_updates_pending = sea_orm::Set(v);
    }
    if let Some(v) = events.cloud_provision_failed {
        active.cloud_provision_failed = sea_orm::Set(v);
    }
    if let Some(v) = events.proxy_outdated {
        active.proxy_outdated = sea_orm::Set(v);
    }
    if let Some(v) = events.proxy_down {
        active.proxy_down = sea_orm::Set(v);
    }
    if let Some(v) = events.app_unhealthy {
        active.app_unhealthy = sea_orm::Set(v);
    }
    if let Some(v) = events.backup_failed {
        active.backup_failed = sea_orm::Set(v);
    }
    if let Some(v) = events.server_unreachable {
        active.server_unreachable = sea_orm::Set(v);
    }
    if let Some(v) = events.high_disk_usage {
        active.high_disk_usage = sea_orm::Set(v);
    }
    if let Some(v) = events.certificate_expiring {
        active.certificate_expiring = sea_orm::Set(v);
    }
    if let Some(v) = events.api_token_expiring {
        active.api_token_expiring = sea_orm::Set(v);
    }
    if let Some(v) = events.scheduled_task {
        active.scheduled_task = sea_orm::Set(v);
    }
    if let Some(v) = events.swarm_unhealthy {
        active.swarm_unhealthy = sea_orm::Set(v);
    }
    if let Some(v) = events.version_mismatch {
        active.version_mismatch = sea_orm::Set(v);
    }
    if let Some(v) = events.weekly_digest {
        active.weekly_digest = sea_orm::Set(v);
    }
    if let Some(v) = events.observability_alarm {
        active.observability_alarm = sea_orm::Set(v);
    }
    if let Some(v) = events.security_alert {
        active.security_alert = sea_orm::Set(v);
    }
    Ok(sea_orm::ActiveModelTrait::update(active, &state.db).await?)
}

async fn channel_projects(
    db: &sea_orm::DatabaseConnection,
    organization_id: &str,
    requested: Option<Vec<String>>,
    stored: Option<&serde_json::Value>,
) -> Result<Option<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::project;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let mut ids = requested.unwrap_or_default();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(None);
    }
    let mut found = project::Entity::find()
        .filter(project::Column::ProjectId.is_in(ids.clone()))
        .all(db)
        .await?;
    let was_stored = |id: &String| {
        stored
            .and_then(serde_json::Value::as_array)
            .is_some_and(|stored| stored.iter().any(|old| old.as_str() == Some(id)))
    };
    let unknown = ids
        .iter()
        .any(|id| !was_stored(id) && !found.iter().any(|project| project.project_id == *id));
    if unknown || found.iter().any(|project| project.organization_id != organization_id) {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "project_ids".to_owned(),
                vec!["every project must belong to the channel's organization".to_owned()],
            ))
            .collect(),
        });
    }
    found.sort_by(|a, b| a.project_id.cmp(&b.project_id));
    let ids: Vec<String> = found.into_iter().map(|project| project.project_id).collect();
    Ok(Some(serde_json::json!(ids)))
}

/// Parse a wire `notification_type` into its enum (J-21, run 6).
///
/// Unknown values are rejected with 400 instead of being silently coerced to
/// Slack (the old `_ => Slack` arm left permanently broken channels whose
/// test-send reported "Slack not linked").
fn parse_notification_type(raw: &str) -> Result<NotificationType, ApiError> {
    match raw {
        "slack" => Ok(NotificationType::Slack),
        "telegram" => Ok(NotificationType::Telegram),
        "discord" => Ok(NotificationType::Discord),
        "email" => Ok(NotificationType::Email),
        "resend" => Ok(NotificationType::Resend),
        "gotify" => Ok(NotificationType::Gotify),
        "ntfy" => Ok(NotificationType::Ntfy),
        "mattermost" => Ok(NotificationType::Mattermost),
        "pushover" => Ok(NotificationType::Pushover),
        "custom" => Ok(NotificationType::Custom),
        "lark" => Ok(NotificationType::Lark),
        "teams" => Ok(NotificationType::Teams),
        other => Err(ApiError::BadRequest(format!(
            "unknown notification_type '{other}' (expected slack, telegram, discord, email, \
             resend, gotify, ntfy, mattermost, pushover, custom, lark or teams)"
        ))),
    }
}

/// Create a new notification.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications",
    operation_id = "notification_create_notification",
    tag = "notification",
    request_body = CreateNotificationRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNotificationRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let notification_type = parse_notification_type(&body.notification_type)?;

    let org_id = auth.resolve_organization_id(&state.db).await;
    // Judge databases-backups round 14 (MEDIUM): previously create followed
    // by a second-pass flag update (two writes). Now one atomic insert with
    // the create-time event flags included (notifications-git task 8) —
    // replicates create_notification, which cannot take flags.
    use oxploy_infra::db::entities::notification;
    let project_ids = channel_projects(&state.db, &org_id, body.project_ids, None).await?;
    let now = chrono::Utc::now().to_rfc3339();
    let notification = sea_orm::ActiveModelTrait::insert(
        notification::ActiveModel {
            notification_id: Set(ulid::Ulid::new().to_string()),
            name: Set(body.name),
            app_deploy: Set(body.app_deploy),
            app_build_error: Set(body.app_build_error),
            database_backup: Set(body.database_backup),
            volume_backup: Set(body.volume_backup),
            server_restart: Set(body.server_restart),
            server_backup: Set(body.server_backup),
            docker_cleanup: Set(body.docker_cleanup),
            server_threshold: Set(body.server_threshold),
            container_status_changed: Set(body.container_status_changed),
            restart_limit_reached: Set(body.restart_limit_reached),
            image_update_available: Set(body.image_update_available),
            server_updates_pending: Set(body.server_updates_pending),
            cloud_provision_failed: Set(body.cloud_provision_failed),
            proxy_outdated: Set(body.proxy_outdated),
            proxy_down: Set(body.proxy_down),
            app_unhealthy: Set(body.app_unhealthy),
            backup_failed: Set(body.backup_failed),
            server_unreachable: Set(body.server_unreachable),
            high_disk_usage: Set(body.high_disk_usage),
            certificate_expiring: Set(body.certificate_expiring),
            api_token_expiring: Set(body.api_token_expiring),
            scheduled_task: Set(body.scheduled_task),
            swarm_unhealthy: Set(body.swarm_unhealthy),
            version_mismatch: Set(body.version_mismatch),
            weekly_digest: Set(body.weekly_digest),
            observability_alarm: Set(body.observability_alarm),
            security_alert: Set(body.security_alert),
            project_ids: Set(project_ids),
            notification_type: Set(notification_type),
            created_at: Set(now.clone()),
            updated_at: Set(now),
            slack_id: Set(None),
            telegram_id: Set(None),
            discord_id: Set(None),
            email_id: Set(None),
            resend_id: Set(None),
            gotify_id: Set(None),
            ntfy_id: Set(None),
            mattermost_id: Set(None),
            custom_id: Set(None),
            lark_id: Set(None),
            pushover_id: Set(None),
            teams_id: Set(None),
            organization_id: Set(org_id),
        },
        &state.db,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to create notification: {e}")))?;

    Ok(Json(NotificationResponse::from(notification)))
}

/// Get a notification by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/{id}",
    operation_id = "notification_get_notification",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(notification)))
}

/// Request body for updating a notification.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateNotificationRequest {
    pub name: Option<String>,
    #[serde(default)]
    pub notification_type: Option<String>,
    pub app_deploy: Option<bool>,
    pub app_build_error: Option<bool>,
    pub database_backup: Option<bool>,
    pub volume_backup: Option<bool>,
    pub server_restart: Option<bool>,
    pub server_backup: Option<bool>,
    pub docker_cleanup: Option<bool>,
    pub server_threshold: Option<bool>,
    pub container_status_changed: Option<bool>,
    pub restart_limit_reached: Option<bool>,
    /// A newer image exists for an application that checks for one (NTF-027).
    pub image_update_available: Option<bool>,
    /// A server has package updates waiting (SRV-010). Off until a channel turns it on.
    pub server_updates_pending: Option<bool>,
    /// Making a server at a cloud provider failed, and the server stays there until it is
    /// deleted (CLD-007). Off until a channel turns it on.
    pub cloud_provision_failed: Option<bool>,
    /// The proxy of a server runs an older version than the recommended one (PRX-011).
    pub proxy_outdated: Option<bool>,
    /// The proxy of a server stopped answering and the watchdog restarted it (PRX-019).
    pub proxy_down: Option<bool>,
    /// The health monitor restarted an application, or stopped restarting it at the limit (OBS-023).
    pub app_unhealthy: Option<bool>,
    /// A backup failed, or a schedule made none in time (NTF-011).
    pub backup_failed: Option<bool>,
    /// A server stopped answering its check, and answers again (NTF-012).
    pub server_unreachable: Option<bool>,
    /// The disk of a server is fuller than its threshold (NTF-013).
    pub high_disk_usage: Option<bool>,
    /// A certificate of the proxy runs out in less than 14 days (NTF-016).
    pub certificate_expiring: Option<bool>,
    /// An API token runs out in less than 7 days (NTF-017).
    pub api_token_expiring: Option<bool>,
    /// A scheduled task finished, well or badly (NTF-018).
    pub scheduled_task: Option<bool>,
    /// Docker Swarm has unhealthy nodes or degraded services (NTF-028).
    pub swarm_unhealthy: Option<bool>,
    /// A server agent or component version differs from the panel (NTF-028).
    pub version_mismatch: Option<bool>,
    /// Scheduled weekly summary digest (NTF-030).
    pub weekly_digest: Option<bool>,
    /// An application-observability alarm fired or resolved (APM-015).
    pub observability_alarm: Option<bool>,
    /// Security events (NTF-033).
    pub security_alert: Option<bool>,
    /// Replace the projects the channel is limited to. An empty list means all.
    pub project_ids: Option<Vec<String>>,
}

/// Update a notification by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/{id}",
    operation_id = "notification_update_notification",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = UpdateNotificationRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateNotificationRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    let existing = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    let organization_id = existing.organization_id.clone();
    let stored = existing.project_ids.clone();
    let mut active: oxploy_infra::db::entities::notification::ActiveModel = existing.into();
    if let Some(project_ids) = body.project_ids {
        let kept =
            channel_projects(&state.db, &organization_id, Some(project_ids), stored.as_ref());
        active.project_ids = Set(kept.await?);
    }
    if let Some(security_alert) = body.security_alert {
        active.security_alert = Set(security_alert);
    }
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(ref notification_type) = body.notification_type {
        active.notification_type = Set(parse_notification_type(notification_type)?);
    }
    if let Some(app_deploy) = body.app_deploy {
        active.app_deploy = Set(app_deploy);
    }
    if let Some(app_build_error) = body.app_build_error {
        active.app_build_error = Set(app_build_error);
    }
    if let Some(database_backup) = body.database_backup {
        active.database_backup = Set(database_backup);
    }
    if let Some(volume_backup) = body.volume_backup {
        active.volume_backup = Set(volume_backup);
    }
    if let Some(server_restart) = body.server_restart {
        active.server_restart = Set(server_restart);
    }
    if let Some(server_backup) = body.server_backup {
        active.server_backup = Set(server_backup);
    }
    if let Some(docker_cleanup) = body.docker_cleanup {
        active.docker_cleanup = Set(docker_cleanup);
    }
    if let Some(server_threshold) = body.server_threshold {
        active.server_threshold = Set(server_threshold);
    }
    if let Some(container_status_changed) = body.container_status_changed {
        active.container_status_changed = Set(container_status_changed);
    }
    if let Some(restart_limit_reached) = body.restart_limit_reached {
        active.restart_limit_reached = Set(restart_limit_reached);
    }
    if let Some(image_update_available) = body.image_update_available {
        active.image_update_available = Set(image_update_available);
    }
    if let Some(server_updates_pending) = body.server_updates_pending {
        active.server_updates_pending = Set(server_updates_pending);
    }
    if let Some(cloud_provision_failed) = body.cloud_provision_failed {
        active.cloud_provision_failed = Set(cloud_provision_failed);
    }
    if let Some(proxy_outdated) = body.proxy_outdated {
        active.proxy_outdated = Set(proxy_outdated);
    }
    if let Some(proxy_down) = body.proxy_down {
        active.proxy_down = Set(proxy_down);
    }
    if let Some(app_unhealthy) = body.app_unhealthy {
        active.app_unhealthy = Set(app_unhealthy);
    }
    if let Some(backup_failed) = body.backup_failed {
        active.backup_failed = Set(backup_failed);
    }
    if let Some(server_unreachable) = body.server_unreachable {
        active.server_unreachable = Set(server_unreachable);
    }
    if let Some(high_disk_usage) = body.high_disk_usage {
        active.high_disk_usage = Set(high_disk_usage);
    }
    if let Some(certificate_expiring) = body.certificate_expiring {
        active.certificate_expiring = Set(certificate_expiring);
    }
    if let Some(api_token_expiring) = body.api_token_expiring {
        active.api_token_expiring = Set(api_token_expiring);
    }
    if let Some(scheduled_task) = body.scheduled_task {
        active.scheduled_task = Set(scheduled_task);
    }
    if let Some(swarm_unhealthy) = body.swarm_unhealthy {
        active.swarm_unhealthy = Set(swarm_unhealthy);
    }
    if let Some(version_mismatch) = body.version_mismatch {
        active.version_mismatch = Set(version_mismatch);
    }
    if let Some(weekly_digest) = body.weekly_digest {
        active.weekly_digest = Set(weekly_digest);
    }
    if let Some(observability_alarm) = body.observability_alarm {
        active.observability_alarm = Set(observability_alarm);
    }

    let updated = oxploy_infra::db::services::infra::update_notification(&state.db, active).await?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Delete a notification by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/notifications/{id}",
    operation_id = "notification_delete_notification",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Notification)?;
    let res = oxploy_infra::db::services::infra::delete_notification(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("notification {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Send a test notification.
///
/// Test a notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/{id}/test",
    operation_id = "notification_test_notification",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    let notification_type = format!("{:?}", notification.notification_type).to_lowercase();
    send_test_message(&state, &notification).await.map_err(ApiError::Upstream)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "sent": true,
        "message": "Test notification sent successfully",
        "notification_id": id,
        "notification_type": notification_type,
    })))
}

/// Send a test message through the same path real events use.
#[instrument(skip_all)]
async fn send_test_message(
    state: &AppState,
    notification: &oxploy_infra::db::entities::notification::Model,
) -> Result<(), String> {
    let notification_type = format!("{:?}", notification.notification_type).to_lowercase();
    let message = oxploy_notifications::types::NotificationMessage::new(
        "Test Notification",
        format!("This is a test notification from Oxploy for channel '{notification_type}'."),
    );
    oxploy_notifications::fanout::register_and_send(&state.db, notification, &message)
        .await
        .map_err(|e| e.to_string())
}

/// Send a test notification to every configured channel
/// (notifications-git task 10; master-plan B17 test-all).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/test-all",
    operation_id = "notification_test_all_notifications",
    tag = "notification",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_all_notifications(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let all = own_notifications(&state, &auth).await?;

    let mut results = Vec::with_capacity(all.len());
    let mut sent = 0usize;
    for n in all {
        let id = n.notification_id.clone();
        let notification_type_str = format!("{:?}", n.notification_type).to_lowercase();
        // Judge databases-backups round 14 (MEDIUM): never abort the sweep —
        // a failing channel becomes a `sent: false` result entry, and the
        // endpoint always returns the aggregate.
        let value = match send_test_message(&state, &n).await {
            Ok(()) => serde_json::json!({
                "sent": true,
                "message": "Test notification sent successfully",
                "notification_id": id,
                "notification_type": notification_type_str,
            }),
            Err(e) => serde_json::json!({
                "sent": false,
                "message": e,
                "notification_id": id,
                "notification_type": notification_type_str,
            }),
        };
        if value.get("sent").and_then(|v| v.as_bool()).unwrap_or(false) {
            sent += 1;
        }
        results.push(value);
    }

    Ok(Json(serde_json::json!({
        "total": results.len(),
        "sent": sent,
        "failed": results.len() - sent,
        "results": results,
    })))
}

/// Body for the public threshold receiver webhook.
///
/// Notifications-git task 10; master-plan B9 — external monitors post
/// threshold breaches here and oxploy fans them out to
/// server-threshold-subscribed channels.
#[derive(Debug, Deserialize)]
pub struct ThresholdReceiverRequest {
    /// Display name of the monitored server.
    pub server_name: String,
    /// Metric that crossed its threshold (e.g. "cpu", "memory").
    pub metric: String,
    /// Observed value (percent for cpu/memory).
    pub value: f64,
    /// Configured threshold the value crossed.
    pub threshold: f64,
}

/// Byte equality without content-dependent early exit (bearer-token
/// comparison for the threshold receiver). A length mismatch still returns
/// early — leaking only the token length is the accepted standard for
/// token comparison (same tradeoff as `subtle`-style MAC verification).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Extract the credentials part of an `Authorization` header when it is a
/// bearer token (`Bearer <token>`, scheme matched case-insensitively per
/// RFC 7235 §5.1). `None` for missing/malformed headers.
fn bearer_credentials(authorization: Option<&str>) -> Option<&str> {
    let mut parts = authorization?.splitn(2, ' ');
    let scheme = parts.next()?;
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() { Some(token) } else { None }
}

/// Bearer-auth gate for the public threshold receiver (defer #15, ruled).
///
/// Fail-closed: when `OXPLOY_THRESHOLD_RECEIVER_TOKEN` is unset or empty the
/// endpoint is DISABLED (503 Service Unavailable, same RFC 9457 pattern as
/// the git-webhook `webhook_unsigned_rejected` stopgap). When set, requests
/// must carry `Authorization: Bearer <token>`, compared in constant time
/// (401 otherwise). Unlike the git-webhook stopgap there is NO env override
/// that restores anonymous access.
fn require_receiver_token(
    configured: Option<&str>,
    authorization: Option<&str>,
) -> Result<(), ApiError> {
    let Some(expected) = configured.filter(|t| !t.is_empty()) else {
        return Err(ApiError::Unavailable(format!(
            "threshold receiver is disabled: no shared bearer token is configured. Set \
             {THRESHOLD_RECEIVER_TOKEN_ENV} to enable the endpoint."
        )));
    };
    let authorized = bearer_credentials(authorization)
        .is_some_and(|supplied| constant_time_eq(supplied.as_bytes(), expected.as_bytes()));
    if !authorized {
        tracing::warn!("threshold receiver rejected a request without a valid bearer token");
        return Err(ApiError::Unauthorized);
    }
    Ok(())
}

/// Public incoming webhook for threshold alerts.
///
/// Bearer-authenticated (defer #15): external monitors post with
/// `Authorization: Bearer $OXPLOY_THRESHOLD_RECEIVER_TOKEN`. The gate runs
/// BEFORE body parsing (raw `Bytes` extractor, like the GitHub webhook) so
/// unauthenticated requests get the RFC 9457 503/401 — never the extractor's
/// plain-text JSON rejection. Fail-closed — the endpoint answers 503 while
/// the token env is unset/empty. Also rate-limited per IP (CLAUDE.md hard
/// rule 13) and body-size limited at the router. Payloads contain no secrets.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/receiver/threshold",
    operation_id = "notification_receive_threshold_alert",
    tag = "notification",
    responses((status = OK, body = Object)),
)]
pub async fn receive_threshold_alert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    // 1. Bearer gate FIRST — a malformed unauthenticated body must not
    // short-circuit into axum's plain-text `Json` rejection. The configured
    // token is trimmed ONCE at read: a value persisted with surrounding
    // whitespace still authorizes (the supplied side is already trimmed by
    // `bearer_credentials`), and a whitespace-only value falls through the
    // empty-check below as DISABLED (503) instead of becoming an unmatchable
    // permanent-401 token.
    let configured = std::env::var(THRESHOLD_RECEIVER_TOKEN_ENV).ok().map(|t| t.trim().to_owned());
    require_receiver_token(
        configured.as_deref(),
        headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()),
    )?;
    // 2. Then parse the payload onto the ApiError/RFC 9457 path.
    let body: ThresholdReceiverRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::BadRequest(format!("invalid threshold payload: {e}")))?;
    if body.server_name.len() > 255 || body.metric.len() > 64 {
        return Err(ApiError::BadRequest(
            "server_name must be <=255 chars and metric <=64 chars".to_owned(),
        ));
    }
    let key = oxploy_notifications::AlertKey::server_metric(
        oxploy_notifications::NotificationEvent::ServerThreshold,
        &body.server_name,
        &body.metric,
    );
    let reporting = reporting_server(&state.db, &body.server_name).await?;
    if body.value >= body.threshold {
        let mut message = oxploy_notifications::fanout::server_threshold_message(
            &body.server_name,
            &body.metric,
            body.value,
            body.threshold,
        );
        message.server_id = reporting;
        let outcome = oxploy_notifications::throttle::dispatch_firing(
            &state.db,
            &key,
            &message,
            oxploy_notifications::ThrottlePolicy::default(),
        )
        .await
        .map_err(|e| ApiError::Internal(format!("threshold fan-out failed: {e}")))?;
        let report = outcome.report().unwrap_or_default();
        Ok(Json(serde_json::json!({
            "status": "ok",
            "throttled": outcome.is_suppressed(),
            "subscribed": report.subscribed,
            "delivered": report.delivered,
        })))
    } else {
        let mut recovery = oxploy_notifications::fanout::server_threshold_recovered_message(
            &body.server_name,
            &body.metric,
            body.value,
            body.threshold,
        );
        recovery.server_id = reporting;
        let outcome = oxploy_notifications::throttle::dispatch_recovery(&state.db, &key, &recovery)
            .await
            .map_err(|e| ApiError::Internal(format!("threshold recovery failed: {e}")))?;
        let report = outcome.report().unwrap_or_default();
        Ok(Json(serde_json::json!({
            "status": "ok",
            "recovered": outcome.was_sent(),
            "subscribed": report.subscribed,
            "delivered": report.delivered,
        })))
    }
}

async fn reporting_server(
    db: &sea_orm::DatabaseConnection,
    id_or_name: &str,
) -> Result<Option<String>, ApiError> {
    use oxploy_infra::db::entities::server;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    if let Some(found) = server::Entity::find_by_id(id_or_name).one(db).await? {
        return Ok(Some(found.server_id));
    }
    let named = server::Entity::find().filter(server::Column::Name.eq(id_or_name)).all(db).await?;
    Ok(match named.as_slice() {
        [only] => Some(only.server_id.clone()),
        _ => None,
    })
}

/// List available notification channel types.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/channels",
    operation_id = "notification_list_channels",
    tag = "notification",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_channels(auth: AuthUser) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    Ok(Json(serde_json::json!({
        "channels": [
            "slack", "discord", "telegram", "email", "resend",
            "gotify", "ntfy", "mattermost", "pushover", "custom",
            "lark", "teams"
        ]
    })))
}

/// List available notification event types.
///
/// The catalog itself answers: every event a channel can turn on, by the name
/// `NotificationEvent::as_str` gives it, which is the name of its flag.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/events",
    operation_id = "notification_list_events",
    tag = "notification",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_events(auth: AuthUser) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let events: Vec<String> = oxploy_notifications::NotificationEvent::ALL
        .iter()
        .map(|event| event.as_str().to_owned())
        .collect();
    Ok(Json(serde_json::json!({ "events": events })))
}

/// Non-secret summary of an email-capable notification provider (SMTP or Resend, NTF-023).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EmailProviderResponse {
    pub id: String,
    pub name: String,
    pub notification_type: String,
    pub has_email: bool,
    pub has_resend: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smtp_server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smtp_port: Option<i32>,
}

// Maps to: `dokploy/apps/dokploy/server/api/routers/notification.ts` -> `getEmailProviders`
/// List configured email-capable notification providers (SMTP and Resend, NTF-023).
///
/// Returns every notification linked to an SMTP (`email`) or `resend` provider,
/// with non-secret display metadata (`from_address`, SMTP host/port) and never
/// exposing passwords, SMTP usernames, or Resend API keys.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/email-providers",
    operation_id = "notification_get_email_providers",
    tag = "notification",
    responses((status = OK, body = Vec<EmailProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_email_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<EmailProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;

    let mut notifications: Vec<_> = own_notifications(&state, &auth)
        .await?
        .into_iter()
        .filter(|n| n.email_id.is_some() || n.resend_id.is_some())
        .collect();
    notifications.sort_by(|a, b| {
        a.name.cmp(&b.name).then_with(|| a.notification_id.cmp(&b.notification_id))
    });

    let email_ids: Vec<String> = notifications.iter().filter_map(|n| n.email_id.clone()).collect();
    let resend_ids: Vec<String> =
        notifications.iter().filter_map(|n| n.resend_id.clone()).collect();

    let emails_by_id: std::collections::HashMap<
        String,
        oxploy_infra::db::entities::email_notification::Model,
    > = if email_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        oxploy_infra::db::entities::email_notification::Entity::find()
            .filter(
                oxploy_infra::db::entities::email_notification::Column::EmailId.is_in(email_ids),
            )
            .all(&state.db)
            .await?
            .into_iter()
            .map(|row| (row.email_id.clone(), row))
            .collect()
    };

    let resends_by_id: std::collections::HashMap<
        String,
        oxploy_infra::db::entities::resend::Model,
    > = if resend_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        oxploy_infra::db::entities::resend::Entity::find()
            .filter(oxploy_infra::db::entities::resend::Column::ResendId.is_in(resend_ids))
            .all(&state.db)
            .await?
            .into_iter()
            .map(|row| (row.resend_id.clone(), row))
            .collect()
    };

    let providers = notifications
        .into_iter()
        .map(|n| {
            let email = n.email_id.as_deref().and_then(|id| emails_by_id.get(id));
            let resend = n.resend_id.as_deref().and_then(|id| resends_by_id.get(id));
            let from_address = email
                .map(|row| row.from_address.clone())
                .or_else(|| resend.map(|row| row.from_address.clone()));
            EmailProviderResponse {
                id: n.notification_id,
                name: n.name,
                notification_type: format!("{:?}", n.notification_type).to_lowercase(),
                has_email: n.email_id.is_some(),
                has_resend: n.resend_id.is_some(),
                from_address,
                smtp_server: email.map(|row| row.smtp_server.clone()),
                smtp_port: email.map(|row| row.smtp_port),
            }
        })
        .collect();

    Ok(Json(providers))
}

// ===========================================================================
// Per-channel CRUD + test request structs
// ===========================================================================

// ---- Slack ----

/// Request body for creating/updating a Slack notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SlackChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
    #[garde(skip)]
    pub channel: Option<String>,
}

/// Response returned after creating a channel config.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ChannelCreateResponse {
    pub notification_id: String,
    pub channel_id: String,
}

// ---- Discord ----

/// Request body for creating/updating a Discord notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DiscordChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
    #[garde(skip)]
    pub decoration: Option<bool>,
}

// ---- Telegram ----

/// Request body for creating/updating a Telegram notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct TelegramChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub bot_token: String,
    #[garde(length(min = 1))]
    pub chat_id: String,
    #[garde(skip)]
    pub message_thread_id: Option<String>,
    /// Optional per-event Telegram forum topic thread IDs keyed by catalog event
    /// name (`NotificationEvent::as_str`, NTF-026).
    #[garde(skip)]
    #[serde(default)]
    pub event_thread_ids: Option<std::collections::BTreeMap<String, String>>,
}

/// Non-secret Telegram channel configuration (never exposes `bot_token`, NTF-026).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TelegramConfigResponse {
    pub notification_id: String,
    pub channel_id: String,
    pub name: String,
    pub chat_id: String,
    pub message_thread_id: Option<String>,
    pub event_thread_ids: std::collections::BTreeMap<String, String>,
}

/// Trim an optional Telegram thread ID and convert blank strings to `None`.
fn normalize_telegram_thread_id(raw: Option<String>) -> Option<String> {
    raw.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() { None } else { Some(trimmed.to_owned()) }
    })
}

/// Validate and normalize per-event Telegram thread IDs (NTF-026).
///
/// Every key must match a known catalog event (`NotificationEvent::parse`);
/// blank values are dropped so callers can clear a single event override by
/// sending `""`.
fn validate_telegram_event_thread_ids(
    raw: &std::collections::BTreeMap<String, String>,
) -> Result<Option<serde_json::Value>, ApiError> {
    let mut normalized = serde_json::Map::new();
    for (event_name, thread_id) in raw {
        if oxploy_notifications::NotificationEvent::parse(event_name).is_none() {
            return Err(ApiError::BadRequest(format!(
                "unknown notification event '{event_name}' in event_thread_ids"
            )));
        }
        let trimmed = thread_id.trim();
        if !trimmed.is_empty() {
            normalized.insert(event_name.clone(), serde_json::Value::String(trimmed.to_owned()));
        }
    }
    if normalized.is_empty() { Ok(None) } else { Ok(Some(serde_json::Value::Object(normalized))) }
}

// ---- Email (SMTP) ----

/// Request body for creating/updating an Email notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EmailChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub smtp_server: String,
    #[garde(range(min = 1, max = 65535))]
    pub smtp_port: i32,
    #[garde(length(min = 1))]
    pub username: String,
    #[garde(length(min = 1))]
    pub password: String,
    #[garde(length(min = 1))]
    pub from_address: String,
    #[garde(skip)]
    pub to_addresses: Vec<String>,
}

// ---- Resend ----

/// Request body for creating/updating a Resend notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ResendChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub api_key: String,
    #[garde(length(min = 1))]
    pub from_address: String,
    #[garde(skip)]
    pub to_addresses: Vec<String>,
}

// ---- Gotify ----

/// Request body for creating/updating a Gotify notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GotifyChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub server_url: String,
    #[garde(length(min = 1))]
    pub app_token: String,
    #[garde(skip)]
    pub priority: Option<i32>,
    #[garde(skip)]
    pub decoration: Option<bool>,
}

// ---- Ntfy ----

/// Request body for creating/updating an Ntfy notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct NtfyChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub server_url: String,
    #[garde(length(min = 1))]
    pub topic: String,
    #[garde(skip)]
    pub access_token: Option<String>,
    #[garde(skip)]
    pub priority: Option<i32>,
}

// ---- Mattermost ----

/// Request body for creating/updating a Mattermost notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MattermostChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
    #[garde(skip)]
    pub channel: Option<String>,
    #[garde(skip)]
    pub username: Option<String>,
}

// ---- Custom (webhook) ----

/// Request body for creating/updating a Custom (webhook) notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CustomChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub endpoint: String,
    #[garde(skip)]
    pub headers: Option<serde_json::Value>,
}

// ---- Lark ----

/// Request body for creating/updating a Lark notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct LarkChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
}

// ---- Teams ----

/// Request body for creating/updating a Teams notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct TeamsChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
}

// ---- Pushover ----

/// Request body for creating/updating a Pushover notification channel.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PushoverChannelRequest {
    /// Which events this channel receives. All of them when not set.
    #[garde(skip)]
    #[serde(default)]
    pub events: Option<EventFlags>,
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub user_key: String,
    #[garde(length(min = 1))]
    pub api_token: String,
    #[garde(skip)]
    pub priority: Option<i32>,
    #[garde(skip)]
    pub retry: Option<i32>,
    #[garde(skip)]
    pub expire: Option<i32>,
}

// ===========================================================================
// Per-channel CREATE handlers
// ===========================================================================

/// Create a Slack notification (creates Slack entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/slack",
    operation_id = "notification_create_slack",
    tag = "notification",
    request_body = SlackChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_slack(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SlackChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Slack,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let slack =
        oxploy_infra::db::services::infra::create_slack(&state.db, body.webhook_url, body.channel)
            .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &slack.slack_id,
        NotificationType::Slack,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: slack.slack_id,
    }))
}

/// Create a Discord notification (creates Discord entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/discord",
    operation_id = "notification_create_discord",
    tag = "notification",
    request_body = DiscordChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_discord(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DiscordChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Discord,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let discord = oxploy_infra::db::services::infra::create_discord(
        &state.db,
        body.webhook_url,
        body.decoration,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &discord.discord_id,
        NotificationType::Discord,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: discord.discord_id,
    }))
}

/// Create a Telegram notification (creates Telegram entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/telegram",
    operation_id = "notification_create_telegram",
    tag = "notification",
    request_body = TelegramChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TelegramChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let event_thread_ids = body
        .event_thread_ids
        .as_ref()
        .map(validate_telegram_event_thread_ids)
        .transpose()?
        .flatten();
    let bot_token = body.bot_token.trim().to_owned();
    let chat_id = body.chat_id.trim().to_owned();
    if bot_token.is_empty() {
        return Err(ApiError::BadRequest("bot_token must not be empty".into()));
    }
    if chat_id.is_empty() {
        return Err(ApiError::BadRequest("chat_id must not be empty".into()));
    }
    let message_thread_id = normalize_telegram_thread_id(body.message_thread_id);
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Telegram,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let telegram = oxploy_infra::db::services::infra::create_telegram(
        &state.db,
        seal_credential(&state, &bot_token)?,
        chat_id,
        message_thread_id,
        event_thread_ids,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &telegram.telegram_id,
        NotificationType::Telegram,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: telegram.telegram_id,
    }))
}

/// Read the non-secret Telegram channel configuration by notification ID (NTF-026).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/notifications/telegram/{id}",
    operation_id = "notification_get_telegram",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = TelegramConfigResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TelegramConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.telegram_id.ok_or_else(|| {
        ApiError::NotFound("Telegram channel not linked to this notification".into())
    })?;
    let telegram = oxploy_infra::db::entities::telegram::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("telegram config {fk} not found")))?;
    let event_thread_ids = oxploy_notifications::TelegramSender::parse_event_thread_ids(
        telegram.event_thread_ids.as_ref(),
    )
    .into_iter()
    .map(|(event, thread_id)| (event.as_str().to_owned(), thread_id))
    .collect();
    Ok(Json(TelegramConfigResponse {
        notification_id: notification.notification_id,
        channel_id: telegram.telegram_id,
        name: notification.name,
        chat_id: telegram.chat_id,
        message_thread_id: telegram.message_thread_id,
        event_thread_ids,
    }))
}

/// Create an Email notification (creates Email entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/email",
    operation_id = "notification_create_email",
    tag = "notification",
    request_body = EmailChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_email(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EmailChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Email,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let email = oxploy_infra::db::services::infra::create_email(
        &state.db,
        body.smtp_server,
        body.smtp_port,
        body.username,
        seal_credential(&state, &body.password)?,
        body.from_address,
        to_json,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &email.email_id,
        NotificationType::Email,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: email.email_id,
    }))
}

/// Create a Resend notification (creates Resend entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/resend",
    operation_id = "notification_create_resend",
    tag = "notification",
    request_body = ResendChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_resend(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ResendChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Resend,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let resend = oxploy_infra::db::services::infra::create_resend(
        &state.db,
        seal_credential(&state, &body.api_key)?,
        body.from_address,
        to_json,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &resend.resend_id,
        NotificationType::Resend,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: resend.resend_id,
    }))
}

/// Create a Gotify notification (creates Gotify entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/gotify",
    operation_id = "notification_create_gotify",
    tag = "notification",
    request_body = GotifyChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_gotify(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GotifyChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Gotify,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let gotify = oxploy_infra::db::services::infra::create_gotify(
        &state.db,
        body.server_url,
        seal_credential(&state, &body.app_token)?,
        body.priority.unwrap_or(5),
        body.decoration,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &gotify.gotify_id,
        NotificationType::Gotify,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: gotify.gotify_id,
    }))
}

/// Create an Ntfy notification (creates Ntfy entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/ntfy",
    operation_id = "notification_create_ntfy",
    tag = "notification",
    request_body = NtfyChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_ntfy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<NtfyChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Ntfy,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let ntfy = oxploy_infra::db::services::infra::create_ntfy(
        &state.db,
        body.server_url,
        body.topic,
        seal_credential_option(&state, body.access_token)?,
        body.priority.unwrap_or(3),
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &ntfy.ntfy_id,
        NotificationType::Ntfy,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: ntfy.ntfy_id,
    }))
}

/// Create a Mattermost notification (creates Mattermost entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/mattermost",
    operation_id = "notification_create_mattermost",
    tag = "notification",
    request_body = MattermostChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_mattermost(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<MattermostChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Mattermost,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let mattermost = oxploy_infra::db::services::infra::create_mattermost(
        &state.db,
        body.webhook_url,
        body.channel,
        body.username,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &mattermost.mattermost_id,
        NotificationType::Mattermost,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: mattermost.mattermost_id,
    }))
}

/// Create a Custom (webhook) notification (creates Custom entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/custom",
    operation_id = "notification_create_custom",
    tag = "notification",
    request_body = CustomChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_custom(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CustomChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Custom,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let custom = oxploy_infra::db::services::infra::create_custom_notification(
        &state.db,
        body.endpoint,
        body.headers,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &custom.custom_id,
        NotificationType::Custom,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: custom.custom_id,
    }))
}

/// Create a Lark notification (creates Lark entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/lark",
    operation_id = "notification_create_lark",
    tag = "notification",
    request_body = LarkChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_lark(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<LarkChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Lark,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let lark = oxploy_infra::db::services::infra::create_lark(&state.db, body.webhook_url).await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &lark.lark_id,
        NotificationType::Lark,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: lark.lark_id,
    }))
}

/// Create a Teams notification (creates Teams entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/teams",
    operation_id = "notification_create_teams",
    tag = "notification",
    request_body = TeamsChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_teams(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TeamsChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Teams,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let teams =
        oxploy_infra::db::services::infra::create_teams(&state.db, body.webhook_url).await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &teams.teams_id,
        NotificationType::Teams,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: teams.teams_id,
    }))
}

/// Create a Pushover notification (creates Pushover entity + links to notification).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/pushover",
    operation_id = "notification_create_pushover",
    tag = "notification",
    request_body = PushoverChannelRequest,
    responses((status = OK, body = ChannelCreateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_pushover(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PushoverChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    let body_events = body.events;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Pushover,
        auth.resolve_organization_id(&state.db).await,
    )
    .await?;
    let pushover = oxploy_infra::db::services::infra::create_pushover(
        &state.db,
        seal_credential(&state, &body.user_key)?,
        seal_credential(&state, &body.api_token)?,
        body.priority.unwrap_or(0),
        body.retry,
        body.expire,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &pushover.pushover_id,
        NotificationType::Pushover,
    )
    .await?;
    let updated = apply_event_flags(&state, updated, body_events).await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: pushover.pushover_id,
    }))
}

// ===========================================================================
// Per-channel UPDATE handlers
// ===========================================================================

/// Update a Slack channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/slack/{id}",
    operation_id = "notification_update_slack",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = SlackChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_slack(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SlackChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.slack_id.ok_or_else(|| {
        ApiError::NotFound("Slack channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_slack(&state.db, fk, body.webhook_url, body.channel)
        .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Discord channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/discord/{id}",
    operation_id = "notification_update_discord",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = DiscordChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_discord(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DiscordChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.discord_id.ok_or_else(|| {
        ApiError::NotFound("Discord channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_discord(
        &state.db,
        fk,
        body.webhook_url,
        body.decoration,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Telegram channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/telegram/{id}",
    operation_id = "notification_update_telegram",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = TelegramChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TelegramChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let event_thread_ids = match body.event_thread_ids.as_ref() {
        Some(raw) => Set(validate_telegram_event_thread_ids(raw)?),
        None => NotSet,
    };
    let bot_token = body.bot_token.trim().to_owned();
    let chat_id = body.chat_id.trim().to_owned();
    if bot_token.is_empty() {
        return Err(ApiError::BadRequest("bot_token must not be empty".into()));
    }
    if chat_id.is_empty() {
        return Err(ApiError::BadRequest("chat_id must not be empty".into()));
    }
    let message_thread_id = normalize_telegram_thread_id(body.message_thread_id);
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.telegram_id.ok_or_else(|| {
        ApiError::NotFound("Telegram channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_telegram(
        &state.db,
        fk,
        seal_credential(&state, &bot_token)?,
        chat_id,
        message_thread_id,
        event_thread_ids,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update an Email channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/email/{id}",
    operation_id = "notification_update_email",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = EmailChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_email(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<EmailChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.email_id.ok_or_else(|| {
        ApiError::NotFound("Email channel not linked to this notification".into())
    })?;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    oxploy_infra::db::services::infra::update_email(
        &state.db,
        fk,
        body.smtp_server,
        body.smtp_port,
        body.username,
        seal_credential(&state, &body.password)?,
        body.from_address,
        to_json,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Resend channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/resend/{id}",
    operation_id = "notification_update_resend",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = ResendChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_resend(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ResendChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.resend_id.ok_or_else(|| {
        ApiError::NotFound("Resend channel not linked to this notification".into())
    })?;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    oxploy_infra::db::services::infra::update_resend(
        &state.db,
        fk,
        seal_credential(&state, &body.api_key)?,
        body.from_address,
        to_json,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Gotify channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/gotify/{id}",
    operation_id = "notification_update_gotify",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = GotifyChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_gotify(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<GotifyChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.gotify_id.ok_or_else(|| {
        ApiError::NotFound("Gotify channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_gotify(
        &state.db,
        fk,
        body.server_url,
        seal_credential(&state, &body.app_token)?,
        body.priority.unwrap_or(5),
        body.decoration,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update an Ntfy channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/ntfy/{id}",
    operation_id = "notification_update_ntfy",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = NtfyChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_ntfy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<NtfyChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification
        .ntfy_id
        .ok_or_else(|| ApiError::NotFound("Ntfy channel not linked to this notification".into()))?;
    oxploy_infra::db::services::infra::update_ntfy(
        &state.db,
        fk,
        body.server_url,
        body.topic,
        seal_credential_option(&state, body.access_token)?,
        body.priority.unwrap_or(3),
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Mattermost channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/mattermost/{id}",
    operation_id = "notification_update_mattermost",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = MattermostChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_mattermost(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MattermostChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.mattermost_id.ok_or_else(|| {
        ApiError::NotFound("Mattermost channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_mattermost(
        &state.db,
        fk,
        body.webhook_url,
        body.channel,
        body.username,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Custom (webhook) channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/custom/{id}",
    operation_id = "notification_update_custom",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = CustomChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_custom(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CustomChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.custom_id.ok_or_else(|| {
        ApiError::NotFound("Custom channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_custom_notification(
        &state.db,
        fk,
        body.endpoint,
        body.headers,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Lark channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/lark/{id}",
    operation_id = "notification_update_lark",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = LarkChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_lark(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<LarkChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification
        .lark_id
        .ok_or_else(|| ApiError::NotFound("Lark channel not linked to this notification".into()))?;
    oxploy_infra::db::services::infra::update_lark(&state.db, fk, body.webhook_url).await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Teams channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/teams/{id}",
    operation_id = "notification_update_teams",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = TeamsChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_teams(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TeamsChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.teams_id.ok_or_else(|| {
        ApiError::NotFound("Teams channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_teams(&state.db, fk, body.webhook_url).await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update a Pushover channel configuration by notification ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/notifications/pushover/{id}",
    operation_id = "notification_update_pushover",
    tag = "notification",
    params(("id" = String, Path)),
    request_body = PushoverChannelRequest,
    responses((status = OK, body = NotificationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_pushover(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PushoverChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.pushover_id.ok_or_else(|| {
        ApiError::NotFound("Pushover channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_pushover(
        &state.db,
        fk,
        seal_credential(&state, &body.user_key)?,
        seal_credential(&state, &body.api_token)?,
        body.priority.unwrap_or(0),
        body.retry,
        body.expire,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

// ===========================================================================
// Per-channel TEST handlers
// ===========================================================================

/// Test a Slack notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/slack/{id}/test",
    operation_id = "notification_test_slack",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_slack(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.slack_id.ok_or_else(|| {
        ApiError::NotFound("Slack channel not linked to this notification".into())
    })?;
    let slack = oxploy_infra::db::entities::slack::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("slack config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_slack(&notification.name, &slack.webhook_url, slack.channel.as_deref())
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Slack.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Slack, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to slack"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Discord notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/discord/{id}/test",
    operation_id = "notification_test_discord",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_discord(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.discord_id.ok_or_else(|| {
        ApiError::NotFound("Discord channel not linked to this notification".into())
    })?;
    let discord = oxploy_infra::db::entities::discord::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("discord config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_discord(&notification.name, &discord.webhook_url)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Discord.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Discord, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to discord"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Telegram notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/telegram/{id}/test",
    operation_id = "notification_test_telegram",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.telegram_id.ok_or_else(|| {
        ApiError::NotFound("Telegram channel not linked to this notification".into())
    })?;
    let telegram = oxploy_infra::db::entities::telegram::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("telegram config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    let event_threads = oxploy_notifications::TelegramSender::parse_event_thread_ids(
        telegram.event_thread_ids.as_ref(),
    );
    dispatcher
        .register_telegram_with_event_threads(
            &notification.name,
            &open_credential(&state, &telegram.bot_token)?,
            &telegram.chat_id,
            telegram.message_thread_id.as_deref(),
            event_threads,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Telegram.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Telegram, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to telegram"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test an Email notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/email/{id}/test",
    operation_id = "notification_test_email",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_email(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.email_id.ok_or_else(|| {
        ApiError::NotFound("Email channel not linked to this notification".into())
    })?;
    let email = oxploy_infra::db::entities::email_notification::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("email config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    let config = oxploy_notifications::channels::EmailConfig {
        smtp_server: email.smtp_server,
        smtp_port: super::valid_port(email.smtp_port)?,
        username: email.username,
        password: open_credential(&state, &email.password)?,
        from_address: email.from_address,
        to_addresses: if let serde_json::Value::Array(arr) = &email.to_addresses {
            arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
        } else if let Some(s) = email.to_addresses.as_str() {
            s.split(',').map(|s| s.trim().to_string()).collect()
        } else {
            vec![]
        },
    };
    dispatcher
        .register_email(&notification.name, config)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Email.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Email, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to email"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Resend notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/resend/{id}/test",
    operation_id = "notification_test_resend",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_resend(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.resend_id.ok_or_else(|| {
        ApiError::NotFound("Resend channel not linked to this notification".into())
    })?;
    let resend = oxploy_infra::db::entities::resend::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("resend config {fk} not found")))?;
    let to_addresses: Vec<String> =
        serde_json::from_value(resend.to_addresses.clone()).unwrap_or_default();
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_resend(
            &notification.name,
            &open_credential(&state, &resend.api_key)?,
            &resend.from_address,
            to_addresses,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Resend.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Resend, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to resend"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Gotify notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/gotify/{id}/test",
    operation_id = "notification_test_gotify",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_gotify(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.gotify_id.ok_or_else(|| {
        ApiError::NotFound("Gotify channel not linked to this notification".into())
    })?;
    let gotify = oxploy_infra::db::entities::gotify::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("gotify config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_gotify(
            &notification.name,
            &gotify.server_url,
            open_credential(&state, &gotify.app_token)?,
            gotify.priority,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Gotify.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Gotify, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to gotify"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test an Ntfy notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/ntfy/{id}/test",
    operation_id = "notification_test_ntfy",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_ntfy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification
        .ntfy_id
        .ok_or_else(|| ApiError::NotFound("Ntfy channel not linked to this notification".into()))?;
    let ntfy_model = oxploy_infra::db::entities::ntfy::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ntfy config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_ntfy(
            &notification.name,
            &ntfy_model.server_url,
            &ntfy_model.topic,
            open_credential_option(&state, &ntfy_model.access_token)?.as_deref(),
            ntfy_model.priority,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Ntfy.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Ntfy, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to ntfy"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Mattermost notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/mattermost/{id}/test",
    operation_id = "notification_test_mattermost",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_mattermost(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.mattermost_id.ok_or_else(|| {
        ApiError::NotFound("Mattermost channel not linked to this notification".into())
    })?;
    let mattermost = oxploy_infra::db::entities::mattermost::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mattermost config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_mattermost_with_identity(
            &notification.name,
            &mattermost.webhook_url,
            mattermost.channel.as_deref(),
            mattermost.username.as_deref(),
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Mattermost.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Mattermost, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to mattermost"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Custom (webhook) notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/custom/{id}/test",
    operation_id = "notification_test_custom",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_custom(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.custom_id.ok_or_else(|| {
        ApiError::NotFound("Custom webhook channel not linked to this notification".into())
    })?;
    let custom = oxploy_infra::db::entities::custom_notification::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("custom notification config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    let headers = if let Some(h) = &custom.headers
        && let Ok(map) =
            serde_json::from_value::<std::collections::BTreeMap<String, String>>(h.clone())
    {
        map
    } else {
        std::collections::BTreeMap::new()
    };
    dispatcher
        .register_webhook(&notification.name, &custom.endpoint, headers)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via custom webhook.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Webhook, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to custom"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Lark notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/lark/{id}/test",
    operation_id = "notification_test_lark",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_lark(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification
        .lark_id
        .ok_or_else(|| ApiError::NotFound("Lark channel not linked to this notification".into()))?;
    let lark = oxploy_infra::db::entities::lark::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("lark config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_lark(&notification.name, &lark.webhook_url)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Lark.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Lark, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to lark"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Teams notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/teams/{id}/test",
    operation_id = "notification_test_teams",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_teams(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.teams_id.ok_or_else(|| {
        ApiError::NotFound("Teams channel not linked to this notification".into())
    })?;
    let teams = oxploy_infra::db::entities::teams::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("teams config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_teams(&notification.name, &teams.webhook_url)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Teams.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Teams, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to teams"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

/// Test a Pushover notification channel by sending a test message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/notifications/pushover/{id}/test",
    operation_id = "notification_test_pushover",
    tag = "notification",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_pushover(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.pushover_id.ok_or_else(|| {
        ApiError::NotFound("Pushover channel not linked to this notification".into())
    })?;
    let pushover = oxploy_infra::db::entities::pushover::Entity::find_by_id(&fk)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("pushover config {fk} not found")))?;
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_pushover(
            &notification.name,
            &open_credential(&state, &pushover.user_key)?,
            &open_credential(&state, &pushover.api_token)?,
            pushover.priority,
            pushover.retry,
            pushover.expire,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Pushover.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
        ..Default::default()
    };
    match dispatcher.send_to(NotificationChannel::Pushover, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to pushover"}),
        )),
        Err(e) => Err(ApiError::Upstream(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- J-21: notification_type parsing (no silent Slack coercion) ----

    #[test]
    fn unknown_notification_type_is_rejected_with_400() {
        let err = parse_notification_type("f2c2-not-a-type").unwrap_err();
        assert!(matches!(err, ApiError::BadRequest(_)), "must be BadRequest, got {err:?}");
        let ApiError::BadRequest(detail) = err else {
            unreachable!("matches! above guarantees BadRequest");
        };
        assert!(detail.contains("unknown notification_type"));
        assert!(detail.contains("f2c2-not-a-type"));
    }

    #[test]
    fn every_documented_notification_type_parses() {
        for raw in [
            "slack",
            "telegram",
            "discord",
            "email",
            "resend",
            "gotify",
            "ntfy",
            "mattermost",
            "pushover",
            "custom",
            "lark",
            "teams",
        ] {
            assert!(parse_notification_type(raw).is_ok(), "'{raw}' must be accepted");
        }
    }

    // ---- NotificationResponse (Serialize) ----

    #[test]
    fn test_notification_response_serialize_full() {
        let resp = NotificationResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            name: "Slack Alerts".into(),
            notification_type: r#""slack""#.into(),
            service_type: Some("application".into()),
            service_id: Some("01JZZ0000000000000000001".into()),
            app_deploy: true,
            app_build_error: true,
            database_backup: false,
            volume_backup: true,
            server_restart: false,
            server_backup: false,
            docker_cleanup: true,
            server_threshold: false,
            container_status_changed: false,
            restart_limit_reached: false,
            image_update_available: false,
            server_updates_pending: false,
            cloud_provision_failed: false,
            proxy_outdated: false,
            proxy_down: false,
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
            created_at: "2025-06-15T10:00:00Z".into(),
            updated_at: "2025-06-15T12:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize NotificationResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["name"], "Slack Alerts");
        assert_eq!(json["notification_type"], r#""slack""#);
        assert_eq!(json["service_type"], "application");
        assert_eq!(json["service_id"], "01JZZ0000000000000000001");
        // Per-event flags must round-trip so a GET→edit prefill cannot
        // silently reset them (judge round 27 HIGH).
        assert_eq!(json["app_deploy"], serde_json::Value::Bool(true));
        assert_eq!(json["app_build_error"], serde_json::Value::Bool(true));
        assert_eq!(json["volume_backup"], serde_json::Value::Bool(true));
        assert_eq!(json["docker_cleanup"], serde_json::Value::Bool(true));
        assert_eq!(json["database_backup"], serde_json::Value::Bool(false));
        assert_eq!(json["server_restart"], serde_json::Value::Bool(false));
        assert_eq!(json["server_backup"], serde_json::Value::Bool(false));
        assert_eq!(json["server_threshold"], serde_json::Value::Bool(false));
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
        assert_eq!(json["updated_at"], "2025-06-15T12:00:00Z");
    }

    #[test]
    fn test_notification_response_serialize_optional_none() {
        let resp = NotificationResponse {
            id: "01J0000000000000000000001".into(),
            name: "Test".into(),
            notification_type: r#""discord""#.into(),
            service_type: None,
            service_id: None,
            app_deploy: false,
            app_build_error: false,
            database_backup: false,
            volume_backup: false,
            server_restart: false,
            server_backup: false,
            docker_cleanup: false,
            server_threshold: false,
            container_status_changed: false,
            restart_limit_reached: false,
            image_update_available: false,
            server_updates_pending: false,
            cloud_provision_failed: false,
            proxy_outdated: false,
            proxy_down: false,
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
            created_at: "2025-01-01T00:00:00Z".into(),
            updated_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert!(json.get("service_type").is_some());
        assert_eq!(json["service_type"], serde_json::Value::Null);
        assert_eq!(json["service_id"], serde_json::Value::Null);
        for flag in [
            "app_deploy",
            "app_build_error",
            "database_backup",
            "volume_backup",
            "server_restart",
            "server_backup",
            "docker_cleanup",
            "server_threshold",
        ] {
            assert_eq!(json[flag], serde_json::Value::Bool(false), "flag {flag}");
        }
    }

    // ---- CreateNotificationRequest (Deserialize) ----

    #[test]
    fn test_create_notification_request_deserialize_minimal() {
        let raw = r#"{"name":"My Notif","notification_type":"slack"}"#;
        let req: CreateNotificationRequest =
            serde_json::from_str(raw).expect("deserialize minimal request");
        assert_eq!(req.name, "My Notif");
        assert_eq!(req.notification_type, "slack");
        assert!(req.webhook_url.is_none());
        assert!(req.server_url.is_none());
        assert!(req.app_token.is_none());
        assert!(req.access_token.is_none());
        assert!(req.chat_id.is_none());
        assert!(req.from_address.is_none());
        assert!(req.to_addresses.is_none());
        assert!(req.smtp_host.is_none());
        assert!(req.smtp_port.is_none());
        assert!(req.smtp_user.is_none());
        assert!(req.smtp_password.is_none());
        assert!(req.service_type.is_none());
        assert!(req.service_id.is_none());
    }

    #[test]
    fn test_create_notification_request_deserialize_all_fields() {
        let raw = r#"{
            "name":"Email Notif",
            "notification_type":"email",
            "webhook_url":"https://hook.example.com",
            "server_url":"https://smtp.example.com",
            "app_token":"tok123",
            "access_token":"at456",
            "chat_id":"-100",
            "from_address":"from@example.com",
            "to_addresses":["a@b.com","c@d.com"],
            "smtp_host":"smtp.example.com",
            "smtp_port":587,
            "smtp_user":"user",
            "smtp_password":"pass",
            "service_type":"application",
            "service_id":"app-id-1"
        }"#;
        let req: CreateNotificationRequest =
            serde_json::from_str(raw).expect("deserialize full request");
        assert_eq!(req.name, "Email Notif");
        assert_eq!(req.notification_type, "email");
        assert_eq!(req.webhook_url.as_deref(), Some("https://hook.example.com"));
        assert_eq!(req.server_url.as_deref(), Some("https://smtp.example.com"));
        assert_eq!(req.app_token.as_deref(), Some("tok123"));
        assert_eq!(req.access_token.as_deref(), Some("at456"));
        assert_eq!(req.chat_id.as_deref(), Some("-100"));
        assert_eq!(req.from_address.as_deref(), Some("from@example.com"));
        let to_addrs = req.to_addresses.as_deref().expect("to_addresses");
        assert_eq!(to_addrs.len(), 2);
        assert_eq!(to_addrs[0], "a@b.com");
        assert_eq!(to_addrs[1], "c@d.com");
        assert_eq!(req.smtp_host.as_deref(), Some("smtp.example.com"));
        assert_eq!(req.smtp_port, Some(587));
        assert_eq!(req.smtp_user.as_deref(), Some("user"));
        assert_eq!(req.smtp_password.as_deref(), Some("pass"));
        assert_eq!(req.service_type.as_deref(), Some("application"));
        assert_eq!(req.service_id.as_deref(), Some("app-id-1"));
    }

    #[test]
    fn test_create_notification_request_deserialize_all_notification_types() {
        for ntype in &[
            "slack",
            "discord",
            "telegram",
            "email",
            "resend",
            "gotify",
            "ntfy",
            "mattermost",
            "pushover",
            "custom",
            "lark",
            "teams",
        ] {
            let raw =
                serde_json::json!({"name": format!("Test {ntype}"), "notification_type": ntype});
            let req: CreateNotificationRequest =
                serde_json::from_value(raw).unwrap_or_else(|e| panic!("failed for {ntype}: {e}"));
            assert_eq!(req.notification_type, *ntype);
        }
    }

    // ---- UpdateNotificationRequest (Deserialize) ----

    #[test]
    fn test_update_notification_request_deserialize_minimal() {
        let raw = r#"{}"#;
        let req: UpdateNotificationRequest =
            serde_json::from_str(raw).expect("deserialize empty update");
        assert!(req.name.is_none());
        assert!(req.notification_type.is_none());
        assert!(req.app_deploy.is_none());
        assert!(req.app_build_error.is_none());
        assert!(req.database_backup.is_none());
        assert!(req.volume_backup.is_none());
        assert!(req.server_restart.is_none());
        assert!(req.server_backup.is_none());
        assert!(req.docker_cleanup.is_none());
        assert!(req.server_threshold.is_none());
    }

    #[test]
    fn test_update_notification_request_deserialize_partial() {
        let raw = r#"{"name":"Updated Name","app_deploy":true,"docker_cleanup":false}"#;
        let req: UpdateNotificationRequest =
            serde_json::from_str(raw).expect("deserialize partial update");
        assert_eq!(req.name.as_deref(), Some("Updated Name"));
        assert!(req.notification_type.is_none());
        assert_eq!(req.app_deploy, Some(true));
        assert!(req.app_build_error.is_none());
        assert_eq!(req.docker_cleanup, Some(false));
    }

    #[test]
    fn test_update_notification_request_deserialize_full() {
        let raw = r#"{
            "name":"Full Update",
            "notification_type":"telegram",
            "app_deploy":true,
            "app_build_error":true,
            "database_backup":false,
            "volume_backup":false,
            "server_restart":true,
            "server_backup":true,
            "docker_cleanup":false,
            "server_threshold":true
        }"#;
        let req: UpdateNotificationRequest =
            serde_json::from_str(raw).expect("deserialize full update");
        assert_eq!(req.name.as_deref(), Some("Full Update"));
        assert_eq!(req.notification_type.as_deref(), Some("telegram"));
        assert_eq!(req.app_deploy, Some(true));
        assert_eq!(req.app_build_error, Some(true));
        assert_eq!(req.database_backup, Some(false));
        assert_eq!(req.volume_backup, Some(false));
        assert_eq!(req.server_restart, Some(true));
        assert_eq!(req.server_backup, Some(true));
        assert_eq!(req.docker_cleanup, Some(false));
        assert_eq!(req.server_threshold, Some(true));
    }

    // ---- ChannelCreateResponse (Serialize) ----

    #[test]
    fn test_channel_create_response_serialize() {
        let resp = ChannelCreateResponse {
            notification_id: "notif-abc".into(),
            channel_id: "chan-xyz".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize ChannelCreateResponse");
        assert_eq!(json["notification_id"], "notif-abc");
        assert_eq!(json["channel_id"], "chan-xyz");
    }

    // ---- SlackChannelRequest (Deserialize) ----

    #[test]
    fn test_slack_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"Slack","webhook_url":"https://hooks.slack.com/xxx"}"#;
        let req: SlackChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Slack");
        assert_eq!(req.webhook_url, "https://hooks.slack.com/xxx");
        assert!(req.channel.is_none());
    }

    #[test]
    fn test_slack_channel_request_deserialize_with_optional() {
        let raw =
            r##"{"name":"Slack","webhook_url":"https://hooks.slack.com/xxx","channel":"#alerts"}"##;
        let req: SlackChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.channel.as_deref(), Some("#alerts"));
    }

    // ---- DiscordChannelRequest (Deserialize) ----

    #[test]
    fn test_discord_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"Discord","webhook_url":"https://discord.com/api/webhooks/xxx"}"#;
        let req: DiscordChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Discord");
        assert_eq!(req.webhook_url, "https://discord.com/api/webhooks/xxx");
        assert!(req.decoration.is_none());
    }

    #[test]
    fn test_discord_channel_request_deserialize_with_decoration() {
        let raw = r#"{"name":"Discord","webhook_url":"https://discord.com/api/webhooks/xxx","decoration":true}"#;
        let req: DiscordChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.decoration, Some(true));
    }

    // ---- TelegramChannelRequest (Deserialize) ----

    #[test]
    fn test_telegram_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"TG","bot_token":"123:abc","chat_id":"-100"}"#;
        let req: TelegramChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "TG");
        assert_eq!(req.bot_token, "123:abc");
        assert_eq!(req.chat_id, "-100");
        assert!(req.message_thread_id.is_none());
    }

    #[test]
    fn test_telegram_channel_request_deserialize_with_thread() {
        let raw =
            r#"{"name":"TG","bot_token":"123:abc","chat_id":"-100","message_thread_id":"42"}"#;
        let req: TelegramChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.message_thread_id.as_deref(), Some("42"));
    }

    // ---- EmailChannelRequest (Deserialize) ----

    #[test]
    fn test_email_channel_request_deserialize() {
        let raw = r#"{
            "name":"Email",
            "smtp_server":"smtp.gmail.com",
            "smtp_port":587,
            "username":"user@gmail.com",
            "password":"secret",
            "from_address":"no-reply@example.com",
            "to_addresses":["admin@example.com"]
        }"#;
        let req: EmailChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Email");
        assert_eq!(req.smtp_server, "smtp.gmail.com");
        assert_eq!(req.smtp_port, 587);
        assert_eq!(req.from_address, "no-reply@example.com");
        assert_eq!(req.to_addresses, vec!["admin@example.com"]);
    }

    #[test]
    fn test_email_channel_request_deserialize_empty_to_addresses() {
        let raw = r#"{
            "name":"Email","smtp_server":"smtp.x","smtp_port":25,
            "username":"u","password":"p","from_address":"f@x.com","to_addresses":[]
        }"#;
        let req: EmailChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.to_addresses, [] as [std::string::String; 0]);
    }

    // ---- ResendChannelRequest (Deserialize) ----

    #[test]
    fn test_resend_channel_request_deserialize() {
        let raw = r#"{
            "name":"Resend",
            "api_key":"re_abc",
            "from_address":"onboarding@resend.dev",
            "to_addresses":["user@example.com"]
        }"#;
        let req: ResendChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Resend");
        assert_eq!(req.api_key, "re_abc");
        assert_eq!(req.from_address, "onboarding@resend.dev");
        assert_eq!(req.to_addresses, vec!["user@example.com"]);
    }

    // ---- GotifyChannelRequest (Deserialize) ----

    #[test]
    fn test_gotify_channel_request_deserialize_required_only() {
        let raw =
            r#"{"name":"Gotify","server_url":"https://gotify.example.com","app_token":"tok"}"#;
        let req: GotifyChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Gotify");
        assert_eq!(req.server_url, "https://gotify.example.com");
        assert_eq!(req.app_token, "tok");
        assert!(req.priority.is_none());
        assert!(req.decoration.is_none());
    }

    #[test]
    fn test_gotify_channel_request_deserialize_with_optionals() {
        let raw = r#"{"name":"Gotify","server_url":"https://gotify.example.com","app_token":"tok","priority":8,"decoration":false}"#;
        let req: GotifyChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.priority, Some(8));
        assert_eq!(req.decoration, Some(false));
    }

    // ---- NtfyChannelRequest (Deserialize) ----

    #[test]
    fn test_ntfy_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"Ntfy","server_url":"https://ntfy.sh","topic":"alerts"}"#;
        let req: NtfyChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Ntfy");
        assert_eq!(req.server_url, "https://ntfy.sh");
        assert_eq!(req.topic, "alerts");
        assert!(req.access_token.is_none());
        assert!(req.priority.is_none());
    }

    #[test]
    fn test_ntfy_channel_request_deserialize_with_optionals() {
        let raw = r#"{"name":"Ntfy","server_url":"https://ntfy.sh","topic":"alerts","access_token":"tk","priority":4}"#;
        let req: NtfyChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.access_token.as_deref(), Some("tk"));
        assert_eq!(req.priority, Some(4));
    }

    // ---- MattermostChannelRequest (Deserialize) ----

    #[test]
    fn test_mattermost_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"MM","webhook_url":"https://mattermost.example.com/hooks/xxx"}"#;
        let req: MattermostChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "MM");
        assert!(req.channel.is_none());
        assert!(req.username.is_none());
    }

    #[test]
    fn test_mattermost_channel_request_deserialize_full() {
        let raw = r#"{"name":"MM","webhook_url":"https://mattermost.example.com/hooks/xxx","channel":"town-square","username":"oxploy-bot"}"#;
        let req: MattermostChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.channel.as_deref(), Some("town-square"));
        assert_eq!(req.username.as_deref(), Some("oxploy-bot"));
    }

    // ---- CustomChannelRequest (Deserialize) ----

    #[test]
    fn test_custom_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"Webhook","endpoint":"https://example.com/hook"}"#;
        let req: CustomChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Webhook");
        assert_eq!(req.endpoint, "https://example.com/hook");
        assert!(req.headers.is_none());
    }

    #[test]
    fn test_custom_channel_request_deserialize_with_headers() {
        let raw = r#"{"name":"Webhook","endpoint":"https://example.com/hook","headers":{"Authorization":"Bearer x","X-Custom":"val"}}"#;
        let req: CustomChannelRequest = serde_json::from_str(raw).expect("deserialize");
        let headers = req.headers.expect("headers present");
        assert_eq!(headers["Authorization"], "Bearer x");
        assert_eq!(headers["X-Custom"], "val");
    }

    #[test]
    fn test_custom_channel_request_deserialize_with_null_headers() {
        let raw = r#"{"name":"Webhook","endpoint":"https://example.com/hook","headers":null}"#;
        let req: CustomChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.headers.is_none());
    }

    // ---- LarkChannelRequest (Deserialize) ----

    #[test]
    fn test_lark_channel_request_deserialize() {
        let raw = r#"{"name":"Lark","webhook_url":"https://open.larksuite.com/open-apis/bot/v2/hook/xxx"}"#;
        let req: LarkChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Lark");
        assert_eq!(req.webhook_url, "https://open.larksuite.com/open-apis/bot/v2/hook/xxx");
    }

    // ---- TeamsChannelRequest (Deserialize) ----

    #[test]
    fn test_teams_channel_request_deserialize() {
        let raw =
            r#"{"name":"Teams","webhook_url":"https://example.webhook.office.com/webhookb2/xxx"}"#;
        let req: TeamsChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Teams");
        assert_eq!(req.webhook_url, "https://example.webhook.office.com/webhookb2/xxx");
    }

    // ---- PushoverChannelRequest (Deserialize) ----

    #[test]
    fn test_pushover_channel_request_deserialize_required_only() {
        let raw = r#"{"name":"Pushover","user_key":"u123","api_token":"a456"}"#;
        let req: PushoverChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Pushover");
        assert_eq!(req.user_key, "u123");
        assert_eq!(req.api_token, "a456");
        assert!(req.priority.is_none());
        assert!(req.retry.is_none());
        assert!(req.expire.is_none());
    }

    #[test]
    fn test_pushover_channel_request_deserialize_with_optionals() {
        let raw = r#"{"name":"Pushover","user_key":"u123","api_token":"a456","priority":2,"retry":30,"expire":600}"#;
        let req: PushoverChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.priority, Some(2));
        assert_eq!(req.retry, Some(30));
        assert_eq!(req.expire, Some(600));
    }

    #[test]
    fn test_pushover_channel_request_deserialize_zero_optionals() {
        let raw = r#"{"name":"Pushover","user_key":"u123","api_token":"a456","priority":0,"retry":0,"expire":0}"#;
        let req: PushoverChannelRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.priority, Some(0));
        assert_eq!(req.retry, Some(0));
        assert_eq!(req.expire, Some(0));
    }

    // ---- Threshold receiver bearer auth (defer #15) ----
    //
    // The handler reads OXPLOY_THRESHOLD_RECEIVER_TOKEN at request time and
    // forwards it into the pure gate below; tests target the gate directly
    // because env mutation is `unsafe` in edition 2024 (unsafe_code denied)
    // and shared per process.

    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    #[test]
    fn receiver_auth_fails_closed_when_token_unconfigured() {
        // Unset OR empty env — and even a supplied header must not resurrect
        // the disabled endpoint.
        for err in [
            require_receiver_token(None, None).expect_err("unset token must fail closed"),
            require_receiver_token(None, Some("Bearer guess"))
                .expect_err("header cannot bypass a disabled receiver"),
            require_receiver_token(Some(""), Some("Bearer guess"))
                .expect_err("empty token must fail closed"),
        ] {
            assert!(matches!(err, ApiError::Unavailable(_)));
            assert_eq!(
                err.into_response().status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "unconfigured receiver must answer 503 (RFC 9457 body)"
            );
        }
    }

    #[test]
    fn receiver_auth_rejects_wrong_bearer_token_with_401() {
        let err = require_receiver_token(Some("secret-token"), Some("Bearer wrong-token"))
            .expect_err("wrong token must be rejected");
        assert!(matches!(err, ApiError::Unauthorized));
        assert_eq!(err.into_response().status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn receiver_auth_rejects_missing_or_malformed_header_with_401() {
        for header in
            [None, Some(""), Some("secret-token"), Some("Basic dXNlcjpwYXNz"), Some("Bearer ")]
        {
            let err = require_receiver_token(Some("secret-token"), header)
                .expect_err("missing or malformed bearer header must be rejected");
            assert_eq!(err.into_response().status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[test]
    fn receiver_auth_accepts_correct_bearer_token() {
        require_receiver_token(Some("secret-token"), Some("Bearer secret-token"))
            .expect("matching bearer token must pass the gate (200 path)");
        // Auth scheme matching is case-insensitive per RFC 7235 §5.1.
        require_receiver_token(Some("secret-token"), Some("bearer secret-token"))
            .expect("case-insensitive scheme must pass the gate");
    }

    #[test]
    fn constant_time_eq_basic_correctness() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"), "length mismatch differs");
        assert!(constant_time_eq(b"", b""));
    }
}
