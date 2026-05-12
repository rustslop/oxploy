//! Backup management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use garde::Validate;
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
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<BackupResponse>>, ApiError> {
    let backups = oxploy_infra::db::services::infra::find_all_backups(&state.db).await?;
    let items: Vec<BackupResponse> = backups.into_iter().map(BackupResponse::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a backup.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    #[garde(length(min = 1, max = 255))]
    pub service_id: String,
    #[garde(length(max = 255))]
    pub database: Option<String>,
    #[garde(length(max = 255))]
    pub schedule: Option<String>,
    #[garde(skip)]
    pub retention: Option<i32>,
    #[garde(length(max = 255))]
    pub bucket: Option<String>,
    #[garde(length(max = 255))]
    pub access_key: Option<String>,
    #[garde(length(max = 255))]
    pub secret_key: Option<String>,
    #[garde(length(max = 1000))]
    pub endpoint: Option<String>,
    #[garde(length(max = 255))]
    pub region: Option<String>,
}

/// Create a new backup.
pub async fn create_backup(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBackupRequest>,
) -> Result<Json<BackupResponse>, ApiError> {
    body.validate()?;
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
