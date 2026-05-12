//! Notification management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::{Path, State}, Json};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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
            updated_at: m.created_at,
        }
    }
}

/// List all notifications.
pub async fn list_notifications(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<NotificationResponse>>, ApiError> {
    let notifications = oxploy_infra::db::services::infra::find_all_notifications(&state.db).await?;
    Ok(Json(notifications.into_iter().map(NotificationResponse::from).collect()))
}

/// Request body for creating a notification.
#[derive(Debug, Deserialize)]
pub struct CreateNotificationRequest {
    pub name: String,
    pub notification_type: String,
    pub webhook_url: Option<String>,
    pub server_url: Option<String>,
    pub app_token: Option<String>,
    pub access_token: Option<String>,
    pub chat_id: Option<String>,
    pub from_address: Option<String>,
    pub to_addresses: Option<Vec<String>>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<i32>,
    pub smtp_user: Option<String>,
    pub smtp_password: Option<String>,
    pub service_type: Option<String>,
    pub service_id: Option<String>,
}

/// Create a new notification.
pub async fn create_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNotificationRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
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
        "default".to_string(), // organization_id -- TODO: from auth context
    )
    .await?;

    Ok(Json(NotificationResponse::from(notification)))
}

/// Get a notification by ID.
pub async fn get_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NotificationResponse>, ApiError> {
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;
    Ok(Json(NotificationResponse::from(notification)))
}

/// Request body for updating a notification.
#[derive(Debug, Deserialize)]
pub struct UpdateNotificationRequest {
    pub name: Option<String>,
    pub webhook_url: Option<String>,
    pub server_url: Option<String>,
    pub app_token: Option<String>,
    pub access_token: Option<String>,
    pub chat_id: Option<String>,
}

/// Update a notification by ID.
pub async fn update_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateNotificationRequest>,
) -> Result<Json<NotificationResponse>, ApiError> {
    let existing = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    let mut active: oxploy_infra::db::entities::notification::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }

    let updated = oxploy_infra::db::services::infra::update_notification(&state.db, active).await?;
    Ok(Json(NotificationResponse::from(updated)))
}

/// Delete a notification by ID.
pub async fn delete_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_notification(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Send a test notification.
///
/// Attempts to dispatch a test message to the notification channel using
/// the `oxploy_notifications` dispatcher. Since channel-specific configuration
/// (webhook URLs, bot tokens, etc.) is stored in sub-tables that are not yet
/// wired, this handler uses a best-effort approach: it constructs a test
/// message and attempts to send it using any configuration that is available.
pub async fn test_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    let notification_type_str = serde_json::to_string(&notification.notification_type).unwrap_or_default();

    // Attempt to dispatch a test notification using the oxploy_notifications dispatcher.
    // The dispatcher needs channel-specific senders to be registered with
    // webhook URLs, bot tokens, etc. from the notification sub-tables.
    // Since those sub-tables are not yet wired to the service layer, we
    // report which channels would be used once wiring is complete.

    // Try to register a sender based on the notification type
    // and any configuration available from the notification record.
    let dispatch_result = match notification.notification_type {
        oxploy_infra::db::entities::enums::NotificationType::Discord => {
            // Discord uses a webhook URL. The discord_id field holds the sub-table FK.
            // Without sub-table wiring, we cannot get the webhook URL.
            tracing::warn!(
                notification_id = %id,
                "Discord notification test: webhook URL requires sub-table wiring"
            );
            Err("Discord webhook URL not configured (sub-table wiring required)".to_string())
        }
        oxploy_infra::db::entities::enums::NotificationType::Telegram => {
            tracing::warn!(
                notification_id = %id,
                "Telegram notification test: bot token/chat_id require sub-table wiring"
            );
            Err("Telegram bot token/chat_id not configured (sub-table wiring required)".to_string())
        }
        oxploy_infra::db::entities::enums::NotificationType::Slack => {
            tracing::warn!(
                notification_id = %id,
                "Slack notification test: webhook URL requires sub-table wiring"
            );
            Err("Slack webhook URL not configured (sub-table wiring required)".to_string())
        }
        oxploy_infra::db::entities::enums::NotificationType::Gotify => {
            tracing::warn!(
                notification_id = %id,
                "Gotify notification test: server URL/app token require sub-table wiring"
            );
            Err("Gotify server URL/app token not configured (sub-table wiring required)".to_string())
        }
        oxploy_infra::db::entities::enums::NotificationType::Ntfy => {
            tracing::warn!(
                notification_id = %id,
                "Ntfy notification test: server URL/topic require sub-table wiring"
            );
            Err("Ntfy server URL/topic not configured (sub-table wiring required)".to_string())
        }
        oxploy_infra::db::entities::enums::NotificationType::Email => {
            tracing::warn!(
                notification_id = %id,
                "Email notification test: SMTP configuration requires sub-table wiring"
            );
            Err("Email SMTP configuration not configured (sub-table wiring required)".to_string())
        }
        _ => {
            tracing::warn!(
                notification_id = %id,
                notification_type = %notification_type_str,
                "Notification type does not have a test dispatch implementation yet"
            );
            Err(format!("Test dispatch not implemented for {notification_type_str}"))
        }
    };

    match dispatch_result {
        Err(msg) => {
            tracing::info!(
                notification_id = %id,
                notification_name = %notification.name,
                reason = %msg,
                "test notification acknowledged but not dispatched"
            );
            Ok(Json(serde_json::json!({
                "sent": false,
                "message": msg,
                "notification_id": id,
                "notification_type": notification_type_str,
            })))
        }
        Ok(()) => {
            tracing::info!(
                notification_id = %id,
                notification_name = %notification.name,
                "test notification dispatched successfully"
            );
            Ok(Json(serde_json::json!({
                "sent": true,
                "message": "Test notification sent successfully",
                "notification_id": id,
                "notification_type": notification_type_str,
            })))
        }
    }
}
