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

/// Request body for updating a volume backup.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateVolumeBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub prefix: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub service_type: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub app_name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub cron_expression: Option<String>,
    #[garde(skip)]
    pub turn_off: Option<bool>,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub destination_id: Option<String>,
}

/// Update a volume backup by ID.
#[instrument(skip_all)]
pub async fn update_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateVolumeBackupRequest>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::VolumeBackup)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::infra::find_volume_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("volume_backup {id} not found")))?;

    use oxploy_infra::db::entities::enums::ServiceType;
    use sea_orm::{ActiveModelTrait, Set};

    let mut active: oxploy_infra::db::entities::volume_backup::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(volume_name) = body.volume_name {
        active.volume_name = Set(volume_name);
    }
    if let Some(prefix) = body.prefix {
        active.prefix = Set(prefix);
    }
    if let Some(service_type) = body.service_type {
        let st = match service_type.as_str() {
            "application" => ServiceType::Application,
            "postgres" => ServiceType::Postgres,
            "mysql" => ServiceType::Mysql,
            "mariadb" => ServiceType::Mariadb,
            "mongo" => ServiceType::Mongo,
            "redis" => ServiceType::Redis,
            "compose" => ServiceType::Compose,
            _ => ServiceType::Application,
        };
        active.service_type = Set(st);
    }
    if let Some(app_name) = body.app_name {
        active.app_name = Set(app_name);
    }
    if let Some(cron_expression) = body.cron_expression {
        active.cron_expression = Set(cron_expression);
    }
    if let Some(turn_off) = body.turn_off {
        active.turn_off = Set(turn_off);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(Some(enabled));
    }
    if let Some(destination_id) = body.destination_id {
        active.destination_id = Set(destination_id);
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(VolumeBackupResponse::from(updated)))
}

/// Run a volume backup manually.
#[instrument(skip_all)]
pub async fn run_volume_backup_manually(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::VolumeBackup)?;
    let backup = oxploy_infra::db::services::infra::find_volume_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("volume_backup {id} not found")))?;

    tracing::info!(
        volume_backup_id = %id,
        volume_name = %backup.volume_name,
        "triggering manual volume backup"
    );

    // Enqueue the backup job via the job queue if available.
    if let Some(ref queue) = state.job_queue {
        use oxploy_jobs::job::BackupJob;
        let job = BackupJob {
            backup_id: id.clone(),
            destination_id: backup.destination_id.clone(),
            app_name: backup.app_name.clone(),
            database_type: "volume".into(),
            service_name: backup.volume_name.clone(),
            database: backup.volume_name.clone(),
            prefix: backup.prefix.clone(),
            keep_latest_count: None,
            backup_type: "volume".into(),
            data_dir: None,
            backup_strategy: oxploy_domain::types::BackupStrategy::default(),
            last_full_backup_s3_key: None,
            incremental_max_chain: None,
        };
        queue
            .push_backup(job)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to enqueue volume backup: {e}")))?;
    } else {
        tracing::warn!("job queue not available, volume backup will not run");
        return Err(ApiError::Internal("Job queue not available".into()));
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "message": "Volume backup triggered",
        "volume_backup_id": id,
    })))
}

/// Request body for restoring a volume backup with logs.
#[derive(Debug, Deserialize)]
pub struct RestoreVolumeBackupWithLogsRequest {
    /// Optional backup file to restore (defaults to latest).
    pub backup_file: Option<String>,
}

/// Restore a volume backup with streaming logs.
#[instrument(skip_all)]
pub async fn restore_volume_backup_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RestoreVolumeBackupWithLogsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::VolumeBackup)?;
    let backup = oxploy_infra::db::services::infra::find_volume_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("volume_backup {id} not found")))?;

    tracing::info!(
        volume_backup_id = %id,
        backup_file = ?body.backup_file,
        "restoring volume backup with logs"
    );

    // Enqueue the restore job via the job queue if available.
    if let Some(ref queue) = state.job_queue {
        use oxploy_jobs::job::VolumeRestoreJob;
        let s3_key = body
            .backup_file
            .unwrap_or_else(|| format!("{}/{}/latest.tar.gz", backup.prefix, backup.volume_name));
        let job = VolumeRestoreJob {
            backup_id: id.clone(),
            destination_id: backup.destination_id.clone(),
            app_name: backup.app_name.clone(),
            prefix: backup.prefix.clone(),
            s3_key,
            volume_name: backup.volume_name.clone(),
            server_id: None,
            log_path: None,
        };
        queue
            .push_volume_restore(job)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to enqueue volume restore: {e}")))?;
    } else {
        tracing::warn!("job queue not available, volume restore will not run");
        return Err(ApiError::Internal("Job queue not available".into()));
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "message": "Volume backup restore triggered",
        "volume_backup_id": id,
    })))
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // VolumeBackupResponse (Serialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_volume_backup_response_serialize_full() {
        let resp = VolumeBackupResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            name: "daily-pg-backup".into(),
            volume_name: "pgdata".into(),
            prefix: "backups/pg".into(),
            service_type: "postgres".into(),
            app_name: "myapp".into(),
            cron_expression: "0 2 * * *".into(),
            turn_off: false,
            enabled: Some(true),
            application_id: Some("01JZZ0000000000000000001".into()),
            destination_id: "dest-abc".into(),
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize VolumeBackupResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["name"], "daily-pg-backup");
        assert_eq!(json["volume_name"], "pgdata");
        assert_eq!(json["prefix"], "backups/pg");
        assert_eq!(json["service_type"], "postgres");
        assert_eq!(json["app_name"], "myapp");
        assert_eq!(json["cron_expression"], "0 2 * * *");
        assert_eq!(json["turn_off"], false);
        assert_eq!(json["enabled"], true);
        assert_eq!(json["application_id"], "01JZZ0000000000000000001");
        assert_eq!(json["destination_id"], "dest-abc");
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_volume_backup_response_serialize_optionals_none() {
        let resp = VolumeBackupResponse {
            id: "01J0000000000000000000001".into(),
            name: "minimal-backup".into(),
            volume_name: "vol1".into(),
            prefix: "b".into(),
            service_type: "application".into(),
            app_name: "app1".into(),
            cron_expression: "0 * * * *".into(),
            turn_off: true,
            enabled: None,
            application_id: None,
            destination_id: "dest-xyz".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["enabled"], serde_json::Value::Null);
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["turn_off"], true);
    }

    #[test]
    fn test_volume_backup_response_serialize_turn_off_true() {
        let resp = VolumeBackupResponse {
            id: "01J0000000000000000000002".into(),
            name: "disabled".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "redis".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: true,
            enabled: Some(false),
            application_id: None,
            destination_id: "d".into(),
            created_at: "2025-02-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["turn_off"], true);
        assert_eq!(json["enabled"], false);
    }

    // ---------------------------------------------------------------------------
    // CreateVolumeBackupRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_create_volume_backup_request_deserialize_minimal() {
        let raw = r#"{
            "name":"my-backup",
            "volume_name":"data-vol",
            "prefix":"backups",
            "service_type":"application",
            "app_name":"myapp",
            "cron_expression":"0 3 * * *",
            "destination_id":"dest-1"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "my-backup");
        assert_eq!(req.volume_name, "data-vol");
        assert_eq!(req.prefix, "backups");
        assert_eq!(req.service_type, "application");
        assert_eq!(req.app_name, "myapp");
        assert_eq!(req.cron_expression, "0 3 * * *");
        assert!(req.turn_off.is_none());
        assert!(req.application_id.is_none());
        assert_eq!(req.destination_id, "dest-1");
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_all_fields() {
        let raw = r#"{
            "name":"full-backup",
            "volume_name":"pgdata",
            "prefix":"pg/backups",
            "service_type":"postgres",
            "app_name":"myapp",
            "cron_expression":"0 */6 * * *",
            "turn_off":true,
            "destination_id":"dest-2",
            "application_id":"app-id-1"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "full-backup");
        assert_eq!(req.turn_off, Some(true));
        assert_eq!(req.application_id.as_deref(), Some("app-id-1"));
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_turn_off_false() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","turn_off":false,"destination_id":"d"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.turn_off, Some(false));
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_null_optionals() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","turn_off":null,"destination_id":"d","application_id":null
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.turn_off.is_none());
        assert!(req.application_id.is_none());
    }

    #[test]
    fn test_create_volume_backup_request_validate_valid() {
        let req = CreateVolumeBackupRequest {
            name: "valid-backup".into(),
            volume_name: "vol".into(),
            prefix: "p".into(),
            service_type: "postgres".into(),
            app_name: "app".into(),
            cron_expression: "0 * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_name() {
        let req = CreateVolumeBackupRequest {
            name: "".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_volume_name() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_prefix() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_service_type() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_app_name() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_cron_expression() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_destination_id() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_name_too_long() {
        let req = CreateVolumeBackupRequest {
            name: "a".repeat(256),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_all_fields_max_length() {
        let req = CreateVolumeBackupRequest {
            name: "a".repeat(255),
            volume_name: "b".repeat(255),
            prefix: "c".repeat(255),
            service_type: "d".repeat(255),
            app_name: "e".repeat(255),
            cron_expression: "f".repeat(255),
            turn_off: Some(true),
            destination_id: "g".repeat(255),
            application_id: Some("h".repeat(255)),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_extra_fields_ignored() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","destination_id":"d","unexpected":123
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "b");
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_missing_required_rejects() {
        let raw = r#"{"name":"b"}"#;
        let result: Result<CreateVolumeBackupRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
