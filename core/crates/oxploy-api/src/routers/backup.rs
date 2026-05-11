//! Backup management endpoints.
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)] pub struct BackupResponse { pub id: String, pub service_type: String, pub service_id: String, pub schedule: Option<String>, pub enabled: bool, pub created_at: String, pub updated_at: String }
#[derive(Debug, Deserialize)] pub struct CreateBackupRequest { pub service_type: String, pub service_id: String, pub database: Option<String>, pub schedule: Option<String>, pub retention: Option<i32>, pub bucket: Option<String>, pub access_key: Option<String>, pub secret_key: Option<String>, pub endpoint: Option<String>, pub region: Option<String> }

pub async fn list_backups(State(_s): State<AppState>) -> Result<Json<Vec<BackupResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_backup(State(_s): State<AppState>, Json(_b): Json<CreateBackupRequest>) -> Result<Json<BackupResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_backup(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<BackupResponse>, ApiError> { Err(ApiError::NotFound("backup not found".into())) }
pub async fn delete_backup(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
