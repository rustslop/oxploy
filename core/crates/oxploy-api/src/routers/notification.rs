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
pub async fn test_notification(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let notification = oxploy_infra::db::services::infra::find_notification_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("notification {id} not found")))?;

    // Build a test message and log the dispatch attempt.
    // Full dispatch requires loading channel-specific configuration from
    // the related sub-tables (slack_id -> webhook_url, etc.) which are not
    // yet wired into service functions. The notification is confirmed to exist.
    let notification_type_str = serde_json::to_string(&notification.notification_type).unwrap_or_default();
    tracing::info!(
        notification_id = %id,
        notification_name = %notification.name,
        notification_type = %notification_type_str,
        "test notification dispatch requested"
    );

    Ok(Json(serde_json::json!({
        "sent": false,
        "message": format!("Test notification for '{}' ({}) logged; channel dispatch requires configuration sub-table wiring", notification.name, notification_type_str)
    })))
}
