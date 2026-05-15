//! Notification management endpoints.

#![allow(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{EntityTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Default organization ID used when no explicit org is provided.
const DEFAULT_ORG_ID: &str = "default";

/// Response for notification resources.
#[derive(Debug, Serialize)]
pub struct NotificationResponse {
    pub id: String,
    pub name: String,
    pub notification_type: String,
    pub service_type: Option<String>,
    pub service_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::notification::Model> for NotificationResponse {
    fn from(m: oxploy_infra::db::entities::notification::Model) -> Self {
        Self {
            id: m.notification_id,
            name: m.name,
            notification_type: serde_json::to_string(&m.notification_type).unwrap_or_default(),
            service_type: None,
            service_id: None,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List all notifications.
#[instrument(skip_all)]
pub async fn list_notifications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<NotificationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::notification::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<NotificationResponse> =
        result.data.into_iter().map(NotificationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a notification.
#[derive(Debug, Deserialize, Validate)]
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
}

/// Create a new notification.
#[instrument(skip_all)]
pub async fn create_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNotificationRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;

    let notification_type = match body.notification_type.as_str() {
        "telegram" => NotificationType::Telegram,
        "discord" => NotificationType::Discord,
        "email" => NotificationType::Email,
        "resend" => NotificationType::Resend,
        "gotify" => NotificationType::Gotify,
        "ntfy" => NotificationType::Ntfy,
        "mattermost" => NotificationType::Mattermost,
        "pushover" => NotificationType::Pushover,
        "custom" => NotificationType::Custom,
        "lark" => NotificationType::Lark,
        "teams" => NotificationType::Teams,
        _ => NotificationType::Slack,
    };

    let org_id = auth.resolve_organization_id(&state.db).await;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name,
        notification_type,
        org_id,
    )
    .await?;

    Ok(Json(NotificationResponse::from(notification)))
}

/// Get a notification by ID.
#[instrument(skip_all)]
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
pub struct UpdateNotificationRequest {
    pub name: Option<String>,
    #[serde(default)]
    pub notification_type: Option<String>,
    pub app_deploy: Option<bool>,
    pub app_build_error: Option<bool>,
    pub database_backup: Option<bool>,
    pub volume_backup: Option<bool>,
    pub dokploy_restart: Option<bool>,
    pub dokploy_backup: Option<bool>,
    pub docker_cleanup: Option<bool>,
    pub server_threshold: Option<bool>,
}

/// Update a notification by ID.
#[instrument(skip_all)]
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

    let mut active: oxploy_infra::db::entities::notification::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(ref notification_type) = body.notification_type {
        use oxploy_infra::db::entities::enums::NotificationType;
        let parsed = match notification_type.as_str() {
            "telegram" => NotificationType::Telegram,
            "discord" => NotificationType::Discord,
            "email" => NotificationType::Email,
            "resend" => NotificationType::Resend,
            "gotify" => NotificationType::Gotify,
            "ntfy" => NotificationType::Ntfy,
            "mattermost" => NotificationType::Mattermost,
            "pushover" => NotificationType::Pushover,
            "custom" => NotificationType::Custom,
            "lark" => NotificationType::Lark,
            "teams" => NotificationType::Teams,
            _ => NotificationType::Slack,
        };
        active.notification_type = Set(parsed);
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
    if let Some(dokploy_restart) = body.dokploy_restart {
        active.dokploy_restart = Set(dokploy_restart);
    }
    if let Some(dokploy_backup) = body.dokploy_backup {
        active.dokploy_backup = Set(dokploy_backup);
    }
    if let Some(docker_cleanup) = body.docker_cleanup {
        active.docker_cleanup = Set(docker_cleanup);
    }
    if let Some(server_threshold) = body.server_threshold {
        active.server_threshold = Set(server_threshold);
    }

    let updated = oxploy_infra::db::services::infra::update_notification(&state.db, active).await?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Delete a notification by ID.
#[instrument(skip_all)]
pub async fn delete_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Notification)?;
    oxploy_infra::db::services::infra::delete_notification(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Send a test notification.
///
/// Test a notification channel by sending a test message.
#[instrument(skip_all)]
pub async fn test_notification(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    let notification_type_str = format!("{:?}", notification.notification_type).to_lowercase();

    use oxploy_infra::db::entities::{
        discord, email_notification, enums, gotify, ntfy, slack, telegram,
    };
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = oxploy_notifications::dispatcher::NotificationDispatcher::new();
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: format!(
            "This is a test notification from Oxploy for channel '{notification_type_str}'."
        ),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };

    let register_result: Result<(), String> = match notification.notification_type {
        enums::NotificationType::Slack => {
            let Some(fk) = notification.slack_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Slack not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let slack: slack::Model = match slack::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Slack config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            dispatcher
                .register_slack(&notification.name, &slack.webhook_url, None::<String>)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Discord => {
            let Some(fk) = notification.discord_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Discord not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let discord: discord::Model = match discord::Entity::find_by_id(fk).one(&state.db).await
            {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Discord config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            dispatcher
                .register_discord(&notification.name, &discord.webhook_url)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Telegram => {
            let Some(fk) = notification.telegram_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Telegram not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let tg: telegram::Model = match telegram::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Telegram config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            dispatcher
                .register_telegram(&notification.name, &tg.bot_token, &tg.chat_id, None::<String>)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Gotify => {
            let Some(fk) = notification.gotify_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Gotify not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let gotify: gotify::Model = match gotify::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Gotify config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            dispatcher
                .register_gotify(&notification.name, &gotify.server_url, &gotify.app_token, 5)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Ntfy => {
            let Some(fk) = notification.ntfy_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Ntfy not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let ntfy_model: ntfy::Model = match ntfy::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Ntfy config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            dispatcher
                .register_ntfy(
                    &notification.name,
                    &ntfy_model.server_url,
                    &ntfy_model.topic,
                    ntfy_model.access_token.as_deref(),
                    ntfy_model.priority,
                )
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Email => {
            let Some(fk) = notification.email_id.as_deref() else {
                return Ok(Json(
                    serde_json::json!({"sent": false, "message": "Email not linked", "notification_id": id, "notification_type": notification_type_str}),
                ));
            };
            let email: email_notification::Model = match email_notification::Entity::find_by_id(fk)
                .one(&state.db)
                .await
            {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": "Email config not found", "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
                Err(e) => {
                    return Ok(Json(
                        serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}),
                    ));
                }
            };
            let config = oxploy_notifications::channels::EmailConfig {
                smtp_server: email.smtp_server,
                smtp_port: email.smtp_port as u16,
                username: email.username,
                password: email.password,
                from_address: email.from_address,
                to_addresses: if let serde_json::Value::Array(arr) = &email.to_addresses {
                    arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
                } else if let Some(s) = email.to_addresses.as_str() {
                    s.split(',').map(|s| s.trim().to_string()).collect()
                } else {
                    vec![]
                },
            };
            dispatcher.register_email(&notification.name, config).map_err(|e| e.to_string())
        }
        _ => Err(format!("Test not implemented for {notification_type_str}")),
    };

    match register_result {
        Err(msg) => Ok(Json(serde_json::json!({
            "sent": false,
            "message": msg,
            "notification_id": id,
            "notification_type": notification_type_str,
        }))),
        Ok(()) => {
            let channel = match notification.notification_type {
                enums::NotificationType::Slack => NotificationChannel::Slack,
                enums::NotificationType::Discord => NotificationChannel::Discord,
                enums::NotificationType::Telegram => NotificationChannel::Telegram,
                enums::NotificationType::Gotify => NotificationChannel::Gotify,
                enums::NotificationType::Ntfy => NotificationChannel::Ntfy,
                enums::NotificationType::Email => NotificationChannel::Email,
                _ => NotificationChannel::Webhook,
            };
            match dispatcher.send_to(channel, &notification.name, &message).await {
                Ok(()) => Ok(Json(serde_json::json!({
                    "sent": true,
                    "message": "Test notification sent successfully",
                    "notification_id": id,
                    "notification_type": notification_type_str,
                }))),
                Err(e) => Ok(Json(serde_json::json!({
                    "sent": false,
                    "message": e.to_string(),
                    "notification_id": id,
                    "notification_type": notification_type_str,
                }))),
            }
        }
    }
}

/// List available notification channel types.
#[instrument(skip_all)]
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
#[instrument(skip_all)]
pub async fn list_events(auth: AuthUser) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    Ok(Json(serde_json::json!({
        "events": [
            "app_build_error", "database_backup", "volume_backup",
            "server_threshold", "docker_cleanup", "build_success",
            "dokploy_backup", "dokploy_restart"
        ]
    })))
}

// ===========================================================================
// Per-channel CRUD + test request structs
// ===========================================================================

// ---- Slack ----

/// Request body for creating/updating a Slack notification channel.
#[derive(Debug, Deserialize, Validate)]
pub struct SlackChannelRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
    #[garde(skip)]
    pub channel: Option<String>,
}

/// Response returned after creating a channel config.
#[derive(Debug, Serialize)]
pub struct ChannelCreateResponse {
    pub notification_id: String,
    pub channel_id: String,
}

// ---- Discord ----

/// Request body for creating/updating a Discord notification channel.
#[derive(Debug, Deserialize, Validate)]
pub struct DiscordChannelRequest {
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
pub struct TelegramChannelRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub bot_token: String,
    #[garde(length(min = 1))]
    pub chat_id: String,
    #[garde(skip)]
    pub message_thread_id: Option<String>,
}

// ---- Email (SMTP) ----

/// Request body for creating/updating an Email notification channel.
#[derive(Debug, Deserialize, Validate)]
pub struct EmailChannelRequest {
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
pub struct ResendChannelRequest {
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
pub struct GotifyChannelRequest {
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
pub struct NtfyChannelRequest {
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
pub struct MattermostChannelRequest {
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
pub struct CustomChannelRequest {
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
pub struct LarkChannelRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
}

// ---- Teams ----

/// Request body for creating/updating a Teams notification channel.
#[derive(Debug, Deserialize, Validate)]
pub struct TeamsChannelRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub webhook_url: String,
}

// ---- Pushover ----

/// Request body for creating/updating a Pushover notification channel.
#[derive(Debug, Deserialize, Validate)]
pub struct PushoverChannelRequest {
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
pub async fn create_slack(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SlackChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Slack,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: slack.slack_id,
    }))
}

/// Create a Discord notification (creates Discord entity + links to notification).
#[instrument(skip_all)]
pub async fn create_discord(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DiscordChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Discord,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: discord.discord_id,
    }))
}

/// Create a Telegram notification (creates Telegram entity + links to notification).
#[instrument(skip_all)]
pub async fn create_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TelegramChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Telegram,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let telegram = oxploy_infra::db::services::infra::create_telegram(
        &state.db,
        body.bot_token,
        body.chat_id,
        body.message_thread_id,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &telegram.telegram_id,
        NotificationType::Telegram,
    )
    .await?;
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: telegram.telegram_id,
    }))
}

/// Create an Email notification (creates Email entity + links to notification).
#[instrument(skip_all)]
pub async fn create_email(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EmailChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Email,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let email = oxploy_infra::db::services::infra::create_email(
        &state.db,
        body.smtp_server,
        body.smtp_port,
        body.username,
        body.password,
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: email.email_id,
    }))
}

/// Create a Resend notification (creates Resend entity + links to notification).
#[instrument(skip_all)]
pub async fn create_resend(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ResendChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let to_json = serde_json::Value::Array(
        body.to_addresses.iter().map(|a| serde_json::Value::String(a.clone())).collect(),
    );
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Resend,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let resend = oxploy_infra::db::services::infra::create_resend(
        &state.db,
        body.api_key,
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: resend.resend_id,
    }))
}

/// Create a Gotify notification (creates Gotify entity + links to notification).
#[instrument(skip_all)]
pub async fn create_gotify(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GotifyChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Gotify,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let gotify = oxploy_infra::db::services::infra::create_gotify(
        &state.db,
        body.server_url,
        body.app_token,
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: gotify.gotify_id,
    }))
}

/// Create an Ntfy notification (creates Ntfy entity + links to notification).
#[instrument(skip_all)]
pub async fn create_ntfy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<NtfyChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Ntfy,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let ntfy = oxploy_infra::db::services::infra::create_ntfy(
        &state.db,
        body.server_url,
        body.topic,
        body.access_token,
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: ntfy.ntfy_id,
    }))
}

/// Create a Mattermost notification (creates Mattermost entity + links to notification).
#[instrument(skip_all)]
pub async fn create_mattermost(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<MattermostChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Mattermost,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: mattermost.mattermost_id,
    }))
}

/// Create a Custom (webhook) notification (creates Custom entity + links to notification).
#[instrument(skip_all)]
pub async fn create_custom(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CustomChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Custom,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: custom.custom_id,
    }))
}

/// Create a Lark notification (creates Lark entity + links to notification).
#[instrument(skip_all)]
pub async fn create_lark(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<LarkChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Lark,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: lark.lark_id,
    }))
}

/// Create a Teams notification (creates Teams entity + links to notification).
#[instrument(skip_all)]
pub async fn create_teams(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TeamsChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Teams,
        DEFAULT_ORG_ID.to_string(),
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
    Ok(Json(ChannelCreateResponse {
        notification_id: updated.notification_id,
        channel_id: teams.teams_id,
    }))
}

/// Create a Pushover notification (creates Pushover entity + links to notification).
#[instrument(skip_all)]
pub async fn create_pushover(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PushoverChannelRequest>,
) -> Result<Json<ChannelCreateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Notification)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::NotificationType;
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name.clone(),
        NotificationType::Pushover,
        DEFAULT_ORG_ID.to_string(),
    )
    .await?;
    let pushover = oxploy_infra::db::services::infra::create_pushover(
        &state.db,
        body.user_key,
        body.api_token,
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
pub async fn update_telegram(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TelegramChannelRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Notification)?;
    body.validate()?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.telegram_id.ok_or_else(|| {
        ApiError::NotFound("Telegram channel not linked to this notification".into())
    })?;
    oxploy_infra::db::services::infra::update_telegram(
        &state.db,
        fk,
        body.bot_token,
        body.chat_id,
        body.message_thread_id,
    )
    .await?;
    let updated = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Update an Email channel configuration by notification ID.
#[instrument(skip_all)]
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
        body.password,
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
        body.api_key,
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
        body.app_token,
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
        body.access_token,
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
        body.user_key,
        body.api_token,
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
    };
    match dispatcher.send_to(NotificationChannel::Slack, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to slack"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Discord notification channel by sending a test message.
#[instrument(skip_all)]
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
    };
    match dispatcher.send_to(NotificationChannel::Discord, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to discord"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Telegram notification channel by sending a test message.
#[instrument(skip_all)]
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
    dispatcher
        .register_telegram(
            &notification.name,
            &telegram.bot_token,
            &telegram.chat_id,
            telegram.message_thread_id.as_deref(),
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Telegram.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Telegram, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to telegram"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test an Email notification channel by sending a test message.
#[instrument(skip_all)]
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
        smtp_port: email.smtp_port as u16,
        username: email.username,
        password: email.password,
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
    };
    match dispatcher.send_to(NotificationChannel::Email, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to email"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Resend notification channel by sending a test message.
#[instrument(skip_all)]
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
    let to_addresses: Vec<String> = serde_json::from_value(resend.to_addresses.clone())
        .unwrap_or_default();
    use oxploy_notifications::dispatcher::NotificationDispatcher;
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = NotificationDispatcher::new();
    dispatcher
        .register_resend(&notification.name, &resend.api_key, &resend.from_address, to_addresses)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Resend.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Resend, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to resend"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Gotify notification channel by sending a test message.
#[instrument(skip_all)]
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
        .register_gotify(&notification.name, &gotify.server_url, &gotify.app_token, gotify.priority)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Gotify.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Gotify, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to gotify"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test an Ntfy notification channel by sending a test message.
#[instrument(skip_all)]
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
            ntfy_model.access_token.as_deref(),
            ntfy_model.priority,
        )
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Ntfy.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Ntfy, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to ntfy"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Mattermost notification channel by sending a test message.
#[instrument(skip_all)]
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
        .register_mattermost(&notification.name, &mattermost.webhook_url)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via Mattermost.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Mattermost, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to mattermost"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Custom (webhook) notification channel by sending a test message.
#[instrument(skip_all)]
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
    let mut headers = std::collections::BTreeMap::new();
    if let Some(h) = &custom.headers {
        if let Ok(map) = serde_json::from_value::<std::collections::BTreeMap<String, String>>(h.clone()) {
            headers = map;
        }
    }
    dispatcher
        .register_webhook(&notification.name, &custom.endpoint, headers)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: "This is a test notification from Oxploy via custom webhook.".into(),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };
    match dispatcher.send_to(NotificationChannel::Webhook, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to custom"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Lark notification channel by sending a test message.
#[instrument(skip_all)]
pub async fn test_lark(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Notification)?;
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    let fk = notification.lark_id.ok_or_else(|| {
        ApiError::NotFound("Lark channel not linked to this notification".into())
    })?;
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
    };
    match dispatcher.send_to(NotificationChannel::Lark, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to lark"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Teams notification channel by sending a test message.
#[instrument(skip_all)]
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
    };
    match dispatcher.send_to(NotificationChannel::Teams, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to teams"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}

/// Test a Pushover notification channel by sending a test message.
#[instrument(skip_all)]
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
            &pushover.user_key,
            &pushover.api_token,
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
    };
    match dispatcher.send_to(NotificationChannel::Pushover, &notification.name, &message).await {
        Ok(()) => Ok(Json(
            serde_json::json!({"status": "ok", "message": "Test notification sent to pushover"}),
        )),
        Err(e) => Ok(Json(serde_json::json!({"status": "error", "message": e.to_string()}))),
    }
}
