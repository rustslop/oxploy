//! Volume backup configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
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
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for volume backup resources.
#[derive(Debug, Serialize)]
pub struct VolumeBackupResponse {
    pub id: String,
    pub name: String,
    pub volume_name: String,
    pub prefix: String,
    pub service_type: String,
    pub app_name: String,
    pub cron_expression: String,
    pub turn_off: bool,
    pub enabled: Option<bool>,
    pub application_id: Option<String>,
    pub destination_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::volume_backup::Model> for VolumeBackupResponse {
    fn from(m: oxploy_infra::db::entities::volume_backup::Model) -> Self {
        Self {
            id: m.volume_backup_id,
            name: m.name,
            volume_name: m.volume_name,
            prefix: m.prefix,
            service_type: serde_json::to_string(&m.service_type).unwrap_or_default(),
            app_name: m.app_name,
            cron_expression: m.cron_expression,
            turn_off: m.turn_off,
            enabled: m.enabled,
            application_id: m.application_id,
            destination_id: m.destination_id,
            created_at: m.created_at,
        }
    }
}

/// List all volume backups.
#[instrument(skip_all)]
pub async fn list_volume_backups(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<VolumeBackupResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::volume_backup::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<VolumeBackupResponse> =
        result.data.into_iter().map(VolumeBackupResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a volume backup.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateVolumeBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub volume_name: String,
    #[garde(length(min = 1, max = 255))]
    pub prefix: String,
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub cron_expression: String,
    #[garde(skip)]
    pub turn_off: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub destination_id: String,
    #[garde(skip)]
    pub application_id: Option<String>,
}

/// Create a new volume backup.
#[instrument(skip_all)]
pub async fn create_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateVolumeBackupRequest>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::VolumeBackup)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::ServiceType;

    let service_type = match body.service_type.as_str() {
        "application" => ServiceType::Application,
        "postgres" => ServiceType::Postgres,
        "mysql" => ServiceType::Mysql,
        "mariadb" => ServiceType::Mariadb,
        "mongo" => ServiceType::Mongo,
        "redis" => ServiceType::Redis,
        "compose" => ServiceType::Compose,
        _ => ServiceType::Application,
    };

    let item = oxploy_infra::db::services::infra::create_volume_backup(
        &state.db,
        body.name,
        body.volume_name,
        body.prefix,
        service_type,
        body.app_name,
        body.cron_expression,
        body.turn_off.unwrap_or(false),
        body.destination_id,
        body.application_id,
    )
    .await?;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Get a volume backup by ID.
#[instrument(skip_all)]
pub async fn get_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let item = oxploy_infra::db::services::infra::find_volume_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("volume_backup {id} not found")))?;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Delete a volume backup by ID.
#[instrument(skip_all)]
pub async fn delete_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::VolumeBackup)?;
    oxploy_infra::db::services::infra::delete_volume_backup(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
