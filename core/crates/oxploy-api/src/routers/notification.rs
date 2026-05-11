//! Notification management endpoints.
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)] pub struct NotificationResponse { pub id: String, pub name: String, pub notification_type: String, pub service_type: Option<String>, pub service_id: Option<String>, pub created_at: String, pub updated_at: String }
#[derive(Debug, Deserialize)] pub struct CreateNotificationRequest { pub name: String, pub notification_type: String, pub webhook_url: Option<String>, pub server_url: Option<String>, pub app_token: Option<String>, pub access_token: Option<String>, pub chat_id: Option<String>, pub from_address: Option<String>, pub to_addresses: Option<Vec<String>>, pub smtp_host: Option<String>, pub smtp_port: Option<i32>, pub smtp_user: Option<String>, pub smtp_password: Option<String>, pub service_type: Option<String>, pub service_id: Option<String> }
#[derive(Debug, Deserialize)] pub struct UpdateNotificationRequest { pub name: Option<String>, pub webhook_url: Option<String>, pub server_url: Option<String>, pub app_token: Option<String>, pub access_token: Option<String>, pub chat_id: Option<String> }

pub async fn list_notifications(State(_s): State<AppState>) -> Result<Json<Vec<NotificationResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_notification(State(_s): State<AppState>, Json(_b): Json<CreateNotificationRequest>) -> Result<Json<NotificationResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_notification(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<NotificationResponse>, ApiError> { Err(ApiError::NotFound("notification not found".into())) }
pub async fn update_notification(State(_s): State<AppState>, Path(_id): Path<String>, Json(_b): Json<UpdateNotificationRequest>) -> Result<Json<NotificationResponse>, ApiError> { Err(ApiError::NotFound("notification not found".into())) }
pub async fn delete_notification(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn test_notification(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"sent": false, "message": "not implemented"}))) }
