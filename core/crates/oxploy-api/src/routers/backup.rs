//! Backup management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for backup resources.
#[derive(Debug, Serialize)]
pub struct BackupResponse {
    pub id: String,
    pub service_type: String,
    pub service_id: String,
    pub schedule: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::backup::Model> for BackupResponse {
    fn from(m: oxploy_infra::db::entities::backup::Model) -> Self {
        Self {
            id: m.backup_id,
            service_type: serde_json::to_string(&m.backup_type).unwrap_or_default(),
            service_id: m.destination_id,
            schedule: m.schedule.clone(),
            enabled: m.enabled.unwrap_or(false),
            created_at: m.schedule.clone(),
            updated_at: m.schedule,
        }
    }
}

/// List all backups.
pub async fn list_backups(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<BackupResponse>>, ApiError> {
    let backups = oxploy_infra::db::services::infra::find_all_backups(&state.db).await?;
    Ok(Json(backups.into_iter().map(BackupResponse::from).collect()))
}

/// Request body for creating a backup.
#[derive(Debug, Deserialize)]
pub struct CreateBackupRequest {
    pub service_type: String,
    pub service_id: String,
    pub database: Option<String>,
    pub schedule: Option<String>,
    pub retention: Option<i32>,
    pub bucket: Option<String>,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub endpoint: Option<String>,
    pub region: Option<String>,
}

/// Create a new backup.
pub async fn create_backup(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBackupRequest>,
) -> Result<Json<BackupResponse>, ApiError> {
    use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};

    let backup_type = match body.service_type.as_str() {
        "compose" => BackupType::Compose,
        _ => BackupType::Database,
    };
    let database_type = match body.service_type.as_str() {
        "postgres" => DatabaseType::Postgres,
        "mariadb" => DatabaseType::Mariadb,
        "mysql" => DatabaseType::Mysql,
        "mongo" => DatabaseType::Mongo,
        _ => DatabaseType::Postgres,
    };

    let backup = oxploy_infra::db::services::infra::create_backup(
        &state.db,
        body.service_id.clone(),
        body.schedule.clone().unwrap_or_default(),
        body.database.clone().unwrap_or_default(),
        String::new(),
        body.service_id.clone(),
        backup_type,
        database_type,
    )
    .await?;

    Ok(Json(BackupResponse::from(backup)))
}

/// Get a backup by ID.
pub async fn get_backup(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BackupResponse>, ApiError> {
    let backup = oxploy_infra::db::services::infra::find_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {id} not found")))?;
    Ok(Json(BackupResponse::from(backup)))
}

/// Delete a backup by ID.
pub async fn delete_backup(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_backup(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
