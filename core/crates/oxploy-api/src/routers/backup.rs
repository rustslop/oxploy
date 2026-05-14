//! Backup management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use garde::Validate;
use serde::{Deserialize, Serialize};
use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id,
    find_postgres_by_id, find_mysql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_libsql_by_id,
};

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
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<BackupResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::backup::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<BackupResponse> = result.data.into_iter().map(BackupResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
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
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBackupRequest>,
) -> Result<Json<BackupResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Backup)?;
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
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BackupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;
    let backup = oxploy_infra::db::services::infra::find_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {id} not found")))?;
    Ok(Json(BackupResponse::from(backup)))
}

/// Delete a backup by ID.
pub async fn delete_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Backup)?;
    oxploy_infra::db::services::infra::delete_backup(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for triggering a restore.
#[derive(Debug, Deserialize)]
pub struct RestoreBackupRequest {
    /// Specific S3 key to restore. If empty, restores the latest backup.
    pub s3_key: Option<String>,
}

/// Response for a restore operation.
#[derive(Debug, Serialize)]
pub struct RestoreResponse {
    pub ok: bool,
    pub backup_id: String,
    pub s3_key: String,
    pub message: String,
}

/// Trigger a restore from a specific backup.
///
/// POST /api/v1/backups/{id}/restore
///
/// Looks up the backup record, finds the associated database entity for
/// credentials, constructs an S3Service from the destination, and spawns
/// a restore job via `tokio::spawn`.
pub async fn restore_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
    Json(body): Json<RestoreBackupRequest>,
) -> Result<Json<RestoreResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    // 1. Load backup record
    let backup = find_backup_by_id(&state.db, &backup_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {backup_id} not found")))?;

    // 2. Load destination for S3 config
    let destination = find_destination_by_id(&state.db, &backup.destination_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("destination {} not found", backup.destination_id)))?;

    // 3. Resolve the S3 key (use provided key, or list and pick latest)
    let s3_key = match body.s3_key {
        Some(key) if !key.is_empty() => key,
        _ => resolve_latest_s3_key(&backup).await?,
    };

    // 4. Load database credentials from the linked entity
    let (database_type, database_user, database_password) =
        resolve_database_credentials(&state.db, &backup, state.encryption_key.as_deref()).await?;

    // 5. Determine service name for container lookup
    let service_name = backup
        .service_name
        .unwrap_or_else(|| backup.app_name.clone());

    // 6. Build and spawn the restore job
    let db = state.db.clone();
    let enc_key = state.encryption_key.clone();
    let job = oxploy_jobs::job::RestoreJob {
        backup_id: backup.backup_id.clone(),
        destination_id: backup.destination_id.clone(),
        app_name: backup.app_name.clone(),
        database_type,
        service_name,
        database: backup.database.clone(),
        prefix: backup.prefix.clone(),
        s3_key: s3_key.clone(),
        server_id: None,
        log_path: None,
        database_user,
        database_password,
    };

    let backup_id_clone = backup.backup_id.clone();
    let _s3_key_clone = s3_key.clone();

    tokio::spawn(async move {
        let endpoint = if destination.endpoint.is_empty() {
            None
        } else {
            Some(destination.endpoint.as_str())
        };

        let access_key = match crypto::decrypt_value(enc_key.as_deref(), &destination.access_key) {
            Ok(k) => k,
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to decrypt destination access key");
                return;
            }
        };
        let secret_key = match crypto::decrypt_value(enc_key.as_deref(), &destination.secret_access_key) {
            Ok(k) => k,
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to decrypt destination secret key");
                return;
            }
        };

        let s3 = oxploy_infra::s3::S3Service::new(
            endpoint,
            &destination.region,
            &destination.bucket,
            &access_key,
            &secret_key,
        )
        .await;

        match s3 {
            Ok(s3) => {
                if let Err(e) = oxploy_jobs::restore::run_restore(&db, &s3, job).await {
                    tracing::error!(backup_id = %backup_id_clone, error = %e, "restore job failed");
                }
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to create S3 client for restore");
            }
        }
    });

    Ok(Json(RestoreResponse {
        ok: true,
        backup_id: backup.backup_id,
        s3_key,
        message: "restore job started".to_owned(),
    }))
}

/// Resolve the latest S3 backup key for a backup config.
///
/// Currently requires the caller to provide `s3_key` explicitly.
/// Future: list objects under the backup prefix and return the most recent.
#[allow(dead_code)]
async fn resolve_latest_s3_key(
    _backup: &oxploy_infra::db::entities::backup::Model,
) -> Result<String, ApiError> {
    Err(ApiError::BadRequest(
        "s3_key is required — automatic latest-key resolution not yet implemented".to_owned(),
    ))
}

/// Resolve database credentials from the linked entity in the backup record.
async fn resolve_database_credentials(
    db: &sea_orm::DatabaseConnection,
    backup: &oxploy_infra::db::entities::backup::Model,
    encryption_key: Option<&Vec<u8>>,
) -> Result<(oxploy_jobs::job::DatabaseRestoreType, String, String), ApiError> {
    use oxploy_jobs::job::DatabaseRestoreType;

    // Check each FK in order of specificity
    if let Some(ref pg_id) = backup.postgres_id {
        let pg = find_postgres_by_id(db, pg_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("postgres {pg_id} not found")))?;
        let db_password = crypto::decrypt_value(encryption_key, &pg.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        return Ok((
            DatabaseRestoreType::Postgres,
            pg.database_user,
            db_password,
        ));
    }

    if let Some(ref mysql_id) = backup.mysql_id {
        let mysql = find_mysql_by_id(db, mysql_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("mysql {mysql_id} not found")))?;
        let db_password = crypto::decrypt_value(encryption_key, &mysql.database_root_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        return Ok((
            DatabaseRestoreType::Mysql,
            String::new(), // MySQL uses root password, not user
            db_password,
        ));
    }

    if let Some(ref mariadb_id) = backup.mariadb_id {
        let mariadb = find_mariadb_by_id(db, mariadb_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("mariadb {mariadb_id} not found")))?;
        let db_password = crypto::decrypt_value(encryption_key, &mariadb.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        return Ok((
            DatabaseRestoreType::Mariadb,
            mariadb.database_user,
            db_password,
        ));
    }

    if let Some(ref mongo_id) = backup.mongo_id {
        let mongo = find_mongo_by_id(db, mongo_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("mongo {mongo_id} not found")))?;
        let db_password = crypto::decrypt_value(encryption_key, &mongo.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        return Ok((
            DatabaseRestoreType::Mongo,
            mongo.database_user,
            db_password,
        ));
    }

    if let Some(ref libsql_id) = backup.libsql_id {
        let _libsql = find_libsql_by_id(db, libsql_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("libsql {libsql_id} not found")))?;
        return Ok((
            DatabaseRestoreType::Libsql,
            String::new(),
            String::new(),
        ));
    }

    Err(ApiError::BadRequest(
        "backup record has no linked database entity".to_owned(),
    ))
}
