//! Notification management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use sea_orm::{EntityTrait, Set};
use serde::{Deserialize, Serialize};
use garde::Validate;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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
pub async fn list_notifications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<NotificationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::notification::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<NotificationResponse> = result.data.into_iter().map(NotificationResponse::from).collect();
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

    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        body.name,
        notification_type,
        DEFAULT_ORG_ID.to_string(), // TODO(#17): resolve from auth context
    )
    .await?;

    Ok(Json(NotificationResponse::from(notification)))
}

/// Get a notification by ID.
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

    use oxploy_infra::db::entities::{discord, email_notification, enums, gotify, ntfy, slack, telegram};
    use oxploy_notifications::types::{NotificationChannel, NotificationMessage};
    let mut dispatcher = oxploy_notifications::dispatcher::NotificationDispatcher::new();
    let message = NotificationMessage {
        title: "Test Notification".into(),
        body: format!("This is a test notification from Oxploy for channel '{notification_type_str}'."),
        severity: oxploy_notifications::types::Severity::Info,
        url: None,
        fields: std::collections::BTreeMap::new(),
    };

    let register_result: Result<(), String> = match notification.notification_type {
        enums::NotificationType::Slack => {
            let Some(fk) = notification.slack_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Slack not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let slack: slack::Model = match slack::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Slack config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
            };
            dispatcher.register_slack(&notification.name, &slack.webhook_url, None::<String>)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Discord => {
            let Some(fk) = notification.discord_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Discord not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let discord: discord::Model = match discord::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Discord config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
            };
            dispatcher.register_discord(&notification.name, &discord.webhook_url)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Telegram => {
            let Some(fk) = notification.telegram_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Telegram not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let tg: telegram::Model = match telegram::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Telegram config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
            };
            dispatcher.register_telegram(&notification.name, &tg.bot_token, &tg.chat_id, None::<String>)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Gotify => {
            let Some(fk) = notification.gotify_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Gotify not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let gotify: gotify::Model = match gotify::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Gotify config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
            };
            dispatcher.register_gotify(&notification.name, &gotify.server_url, &gotify.app_token, 5)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Ntfy => {
            let Some(fk) = notification.ntfy_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Ntfy not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let ntfy_model: ntfy::Model = match ntfy::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Ntfy config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
            };
            dispatcher.register_ntfy(&notification.name, &ntfy_model.server_url, &ntfy_model.topic, ntfy_model.access_token.as_deref(), ntfy_model.priority)
                .map_err(|e| e.to_string())
        }
        enums::NotificationType::Email => {
            let Some(fk) = notification.email_id.as_deref() else {
                return Ok(Json(serde_json::json!({"sent": false, "message": "Email not linked", "notification_id": id, "notification_type": notification_type_str})));
            };
            let email: email_notification::Model = match email_notification::Entity::find_by_id(fk).one(&state.db).await {
                Ok(Some(s)) => s,
                Ok(None) => return Ok(Json(serde_json::json!({"sent": false, "message": "Email config not found", "notification_id": id, "notification_type": notification_type_str}))),
                Err(e) => return Ok(Json(serde_json::json!({"sent": false, "message": e.to_string(), "notification_id": id, "notification_type": notification_type_str}))),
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
            dispatcher.register_email(&notification.name, config)
                .map_err(|e| e.to_string())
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
pub async fn list_channels(
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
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
pub async fn list_events(
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Notification)?;
    Ok(Json(serde_json::json!({
        "events": [
            "app_build_error", "database_backup", "volume_backup",
            "server_threshold", "docker_cleanup", "build_success",
            "dokploy_backup", "dokploy_restart"
        ]
    })))
}
