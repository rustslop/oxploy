//! Backup management endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/backup.ts
//!
//! Provides CRUD for backup configurations, manual backup triggers for each
//! database type, file listing on S3 destinations, and restore with log
//! streaming.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::crypto;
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
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_libsql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for backup resources.
#[derive(Debug, Serialize)]
pub struct BackupResponse {
    pub id: String,
    pub app_name: String,
    pub service_type: String,
    pub destination_id: String,
    pub schedule: String,
    pub enabled: bool,
    pub database: String,
    pub prefix: String,
    pub keep_latest_count: Option<i32>,
    pub database_type: String,
}

impl From<oxploy_infra::db::entities::backup::Model> for BackupResponse {
    fn from(m: oxploy_infra::db::entities::backup::Model) -> Self {
        Self {
            id: m.backup_id,
            app_name: m.app_name,
            service_type: serde_json::to_string(&m.backup_type).unwrap_or_default(),
            destination_id: m.destination_id,
            schedule: m.schedule,
            enabled: m.enabled.unwrap_or(false),
            database: m.database,
            prefix: m.prefix,
            keep_latest_count: m.keep_latest_count,
            database_type: serde_json::to_string(&m.database_type).unwrap_or_default(),
        }
    }
}

/// List all backups.
#[instrument(skip_all)]
pub async fn list_backups(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<BackupResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::backup::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
    let destination =
        find_destination_by_id(&state.db, &backup.destination_id).await?.ok_or_else(|| {
            ApiError::NotFound(format!("destination {} not found", backup.destination_id))
        })?;

    // 3. Resolve the S3 key (use provided key, or list and pick latest)
    let s3_key = match body.s3_key {
        Some(key) if !key.is_empty() => key,
        _ => resolve_latest_s3_key(&state, &backup, &destination).await?,
    };

    // 4. Load database credentials from the linked entity
    let (database_type, database_user, database_password) =
        resolve_database_credentials(&state.db, &backup, state.encryption_key.as_deref()).await?;

    // 5. Determine service name for container lookup
    let service_name = backup.service_name.unwrap_or_else(|| backup.app_name.clone());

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
        let secret_key = match crypto::decrypt_value(
            enc_key.as_deref(),
            &destination.secret_access_key,
        ) {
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

/// Resolve the latest S3 backup key by listing objects under the backup prefix
/// and returning the most recently-named key (sorted lexicographically, which
/// works for ISO-timestamped keys like `20250101_120000.dump`).
async fn resolve_latest_s3_key(
    state: &AppState,
    backup: &oxploy_infra::db::entities::backup::Model,
    destination: &oxploy_infra::db::entities::destination::Model,
) -> Result<String, ApiError> {
    let db_type_str = format!("{:?}", backup.database_type).to_lowercase();
    let prefix = if backup.prefix.is_empty() {
        format!("backups/{}/{}/", backup.app_name, db_type_str)
    } else {
        format!("{}/{}/{}/", backup.prefix, backup.app_name, db_type_str)
    };

    let endpoint = if destination.endpoint.is_empty() {
        None
    } else {
        Some(destination.endpoint.as_str())
    };

    let access_key = crypto::decrypt_value(state.encryption_key.as_deref(), &destination.access_key)
        .map_err(|e| ApiError::Internal(format!("failed to decrypt access key: {e}")))?;
    let secret_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.secret_access_key)
            .map_err(|e| ApiError::Internal(format!("failed to decrypt secret key: {e}")))?;

    let s3 = oxploy_infra::s3::S3Service::new(
        endpoint,
        &destination.region,
        &destination.bucket,
        &access_key,
        &secret_key,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to create S3 client: {e}")))?;

    let mut keys = s3.list_objects(&prefix).await.map_err(|e| {
        ApiError::Internal(format!("failed to list S3 objects under {prefix}: {e}"))
    })?;

    if keys.is_empty() {
        return Err(ApiError::NotFound(format!(
            "no backup files found under S3 prefix {prefix}"
        )));
    }

    keys.sort();
    let latest = keys.into_iter().next_back().unwrap_or_else(|| {
        unreachable!("keys is non-empty after sort")
    });
    tracing::info!(%latest, "resolved latest S3 backup key");
    Ok(latest)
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
        return Ok((DatabaseRestoreType::Postgres, pg.database_user, db_password));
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
        return Ok((DatabaseRestoreType::Mariadb, mariadb.database_user, db_password));
    }

    if let Some(ref mongo_id) = backup.mongo_id {
        let mongo = find_mongo_by_id(db, mongo_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("mongo {mongo_id} not found")))?;
        let db_password = crypto::decrypt_value(encryption_key, &mongo.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        return Ok((DatabaseRestoreType::Mongo, mongo.database_user, db_password));
    }

    if let Some(ref libsql_id) = backup.libsql_id {
        let _libsql = find_libsql_by_id(db, libsql_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("libsql {libsql_id} not found")))?;
        return Ok((DatabaseRestoreType::Libsql, String::new(), String::new()));
    }

    Err(ApiError::BadRequest("backup record has no linked database entity".to_owned()))
}

// ---------------------------------------------------------------------------
// Manual backup triggers
// ---------------------------------------------------------------------------

/// Response returned after triggering a manual backup.
#[derive(Debug, Serialize)]
pub struct ManualBackupResponse {
    /// Whether the backup job was accepted.
    pub ok: bool,
    /// Human-readable status message.
    pub message: String,
}

/// POST /api/v1/backups/{id}/manual/postgres
///
/// Trigger a manual PostgreSQL backup. Looks up the backup config, resolves
/// the postgres entity for the service name and database, builds an S3
/// client from the destination, and spawns a backup job via `tokio::spawn`.
#[instrument(skip(auth, state))]
pub async fn manual_backup_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let pg_id = backup.postgres_id.as_deref().ok_or_else(|| {
        ApiError::BadRequest("backup is not linked to a postgres service".to_owned())
    })?;
    let pg = find_postgres_by_id(&state.db, pg_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {pg_id} not found")))?;

    let service_name = pg.app_name.clone();
    let database = pg.database_name.clone();

    spawn_backup_job(state, backup, "postgres", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "postgres backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/mysql
///
/// Trigger a manual MySQL backup.
#[instrument(skip(auth, state))]
pub async fn manual_backup_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let mysql_id = backup.mysql_id.as_deref().ok_or_else(|| {
        ApiError::BadRequest("backup is not linked to a mysql service".to_owned())
    })?;
    let mysql = find_mysql_by_id(&state.db, mysql_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mysql {mysql_id} not found")))?;

    let service_name = mysql.app_name.clone();
    let database = mysql.database_name.clone();

    spawn_backup_job(state, backup, "mysql", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "mysql backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/mariadb
///
/// Trigger a manual MariaDB backup.
#[instrument(skip(auth, state))]
pub async fn manual_backup_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let mariadb_id = backup.mariadb_id.as_deref().ok_or_else(|| {
        ApiError::BadRequest("backup is not linked to a mariadb service".to_owned())
    })?;
    let mariadb = find_mariadb_by_id(&state.db, mariadb_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mariadb {mariadb_id} not found")))?;

    let service_name = mariadb.app_name.clone();
    let database = mariadb.database_name.clone();

    spawn_backup_job(state, backup, "mariadb", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "mariadb backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/mongo
///
/// Trigger a manual MongoDB backup.
#[instrument(skip(auth, state))]
pub async fn manual_backup_mongo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let mongo_id = backup.mongo_id.as_deref().ok_or_else(|| {
        ApiError::BadRequest("backup is not linked to a mongo service".to_owned())
    })?;
    let mongo = find_mongo_by_id(&state.db, mongo_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mongo {mongo_id} not found")))?;

    let service_name = mongo.app_name.clone();
    // Mongo uses `name` as the database name.
    let database = mongo.name.clone();

    spawn_backup_job(state, backup, "mongo", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "mongo backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/libsql
///
/// Trigger a manual LibSQL backup.
#[instrument(skip(auth, state))]
pub async fn manual_backup_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let libsql_id = backup.libsql_id.as_deref().ok_or_else(|| {
        ApiError::BadRequest("backup is not linked to a libsql service".to_owned())
    })?;
    let libsql = find_libsql_by_id(&state.db, libsql_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {libsql_id} not found")))?;

    let service_name = libsql.app_name.clone();
    // LibSQL uses `name` as the database name.
    let database = libsql.name.clone();

    spawn_backup_job(state, backup, "libsql", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "libsql backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/compose
///
/// Trigger a manual compose backup. Backs up all volumes from a compose
/// stack by archiving them and uploading to S3.
#[instrument(skip(auth, state))]
pub async fn manual_backup_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    if backup.compose_id.is_none() {
        return Err(ApiError::BadRequest("backup is not linked to a compose service".to_owned()));
    }

    let service_name = backup.service_name.clone().unwrap_or_else(|| backup.app_name.clone());
    let database = backup.database.clone();

    spawn_backup_job(state, backup, "compose", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "compose backup job started".to_owned() }))
}

/// POST /api/v1/backups/{id}/manual/webserver
///
/// Trigger a manual web-server backup. Backs up the Traefik config, ACME
/// certificates, and any other web-server settings to S3.
#[instrument(skip(auth, state))]
pub async fn manual_backup_webserver(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
) -> Result<Json<ManualBackupResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;
    let backup = load_backup_for_manual_run(&state, &backup_id).await?;

    let service_name = backup.service_name.clone().unwrap_or_default();
    let database = backup.database.clone();

    spawn_backup_job(state, backup, "web-server", &service_name, &database);
    Ok(Json(ManualBackupResponse { ok: true, message: "web-server backup job started".to_owned() }))
}

// ---------------------------------------------------------------------------
// List backup files
// ---------------------------------------------------------------------------

/// Query parameters for listing backup files on a destination.
#[derive(Debug, Deserialize)]
pub struct ListBackupFilesParams {
    /// S3 prefix or search path to filter files under.
    pub search: Option<String>,
    /// Optional server ID (reserved for remote execution).
    pub server_id: Option<String>,
}

/// A single file entry returned from the S3 bucket listing.
#[derive(Debug, Serialize)]
pub struct BackupFileEntry {
    /// Full S3 key (path).
    pub path: String,
    /// File name (last path segment).
    pub name: String,
    /// File size in bytes.
    pub size: u64,
    /// Whether this entry is a directory.
    pub is_dir: bool,
}

/// Response for listing backup files.
#[derive(Debug, Serialize)]
pub struct ListBackupFilesResponse {
    /// List of matching files (max 100).
    pub files: Vec<BackupFileEntry>,
    /// Total number of files found before truncation.
    pub total: usize,
}

/// GET /api/v1/backups/{id}/files
///
/// List files in the S3 bucket/prefix configured for this backup's
/// destination. Supports an optional `search` query parameter to filter
/// results by path substring.
#[instrument(skip(auth, state))]
pub async fn list_backup_files(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
    Query(params): Query<ListBackupFilesParams>,
) -> Result<Json<ListBackupFilesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;

    let backup = find_backup_by_id(&state.db, &backup_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {backup_id} not found")))?;

    let destination =
        find_destination_by_id(&state.db, &backup.destination_id).await?.ok_or_else(|| {
            ApiError::NotFound(format!("destination {} not found", backup.destination_id))
        })?;

    // Build the list prefix from the backup config.
    let base_prefix = if backup.prefix.is_empty() {
        format!("backups/{}/", backup.app_name)
    } else {
        backup.prefix.clone()
    };

    // Decrypt S3 credentials.
    let enc_key = state.encryption_key.as_deref();
    let access_key = crypto::decrypt_value(enc_key, &destination.access_key).map_err(|e| {
        ApiError::Internal(format!("failed to decrypt destination access key: {e}"))
    })?;
    let secret_key =
        crypto::decrypt_value(enc_key, &destination.secret_access_key).map_err(|e| {
            ApiError::Internal(format!("failed to decrypt destination secret key: {e}"))
        })?;

    let endpoint =
        if destination.endpoint.is_empty() { None } else { Some(destination.endpoint.as_str()) };

    let s3 = oxploy_infra::s3::S3Service::new(
        endpoint,
        &destination.region,
        &destination.bucket,
        &access_key,
        &secret_key,
    )
    .await
    .map_err(|e| ApiError::Upstream(format!("failed to create S3 client: {e}")))?;

    let all_keys = s3
        .list_objects(&base_prefix)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to list S3 objects: {e}")))?;

    // Apply search filter if provided.
    let search_term = params.search.as_deref().unwrap_or("").to_lowercase();
    let filtered: Vec<BackupFileEntry> = all_keys
        .iter()
        .filter(|key| {
            if search_term.is_empty() {
                return true;
            }
            key.to_lowercase().contains(&search_term)
        })
        .map(|key| {
            let name = key.rsplit('/').next().unwrap_or(key).to_owned();
            BackupFileEntry {
                path: key.clone(),
                name,
                size: 0, // S3 list_objects only returns keys, not sizes
                is_dir: key.ends_with('/'),
            }
        })
        .take(100)
        .collect();

    let total = all_keys.len();

    Ok(Json(ListBackupFilesResponse { files: filtered, total }))
}

// ---------------------------------------------------------------------------
// Restore with logs (stub — WebSocket log streaming is the real implementation)
// ---------------------------------------------------------------------------

/// Request body for a restore-with-logs operation.
#[derive(Debug, Deserialize)]
pub struct RestoreWithLogsRequest {
    /// The specific backup file (S3 key) to restore.
    pub backup_file: String,
    /// Database type override (postgres, mysql, mariadb, mongo, libsql, web-server).
    pub database_type: Option<String>,
    /// Backup type (database or compose).
    pub backup_type: Option<String>,
    /// ID of the database/compose service to restore into.
    pub database_id: Option<String>,
}

/// Response for a restore-with-logs operation.
#[derive(Debug, Serialize)]
pub struct RestoreWithLogsResponse {
    /// Whether the restore job was accepted.
    pub ok: bool,
    /// The backup ID being restored.
    pub backup_id: String,
    /// Human-readable status message.
    pub message: String,
}

/// POST /api/v1/backups/{id}/restore-with-logs
///
/// Restore a backup with log streaming. This endpoint spawns a restore job
/// in the background. For real-time log streaming, clients should use the
/// WebSocket `/ws/listen-deployment/{deployment_id}` endpoint.
///
/// The restore is dispatched based on the `database_type` and `backup_type`
/// fields in the request body.
#[instrument(skip(auth, state))]
pub async fn restore_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
    Json(body): Json<RestoreWithLogsRequest>,
) -> Result<Json<RestoreWithLogsResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;

    let backup = find_backup_by_id(&state.db, &backup_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {backup_id} not found")))?;

    let destination =
        find_destination_by_id(&state.db, &backup.destination_id).await?.ok_or_else(|| {
            ApiError::NotFound(format!("destination {} not found", backup.destination_id))
        })?;

    // Resolve database type from request or backup record for the message.
    let database_type = body.database_type.clone().unwrap_or_else(|| {
        serde_json::to_value(backup.database_type)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| "unknown".to_owned())
    });

    // Resolve database credentials.
    let (restore_type, database_user, database_password) =
        resolve_database_credentials(&state.db, &backup, state.encryption_key.as_deref()).await?;

    let service_name = backup.service_name.clone().unwrap_or_else(|| backup.app_name.clone());

    let db = state.db.clone();
    let enc_key = state.encryption_key.clone();

    let job = oxploy_jobs::job::RestoreJob {
        backup_id: backup.backup_id.clone(),
        destination_id: backup.destination_id.clone(),
        app_name: backup.app_name.clone(),
        database_type: restore_type,
        service_name,
        database: backup.database.clone(),
        prefix: backup.prefix.clone(),
        s3_key: body.backup_file.clone(),
        server_id: None,
        log_path: None,
        database_user,
        database_password,
    };

    let backup_id_clone = backup.backup_id.clone();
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
        let secret_key = match crypto::decrypt_value(
            enc_key.as_deref(),
            &destination.secret_access_key,
        ) {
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
                    tracing::error!(backup_id = %backup_id_clone, error = %e, "restore with logs job failed");
                }
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to create S3 client for restore with logs");
            }
        }
    });

    Ok(Json(RestoreWithLogsResponse {
        ok: true,
        backup_id: backup.backup_id,
        message: format!("restore job started for {database_type}"),
    }))
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Load a backup record, returning 404 if not found.
async fn load_backup_for_manual_run(
    state: &AppState,
    backup_id: &str,
) -> Result<oxploy_infra::db::entities::backup::Model, ApiError> {
    let backup = find_backup_by_id(&state.db, backup_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {backup_id} not found")))?;
    Ok(backup)
}

/// Spawn a backup job in the background.
///
/// Resolves the S3 destination credentials, builds an [`S3Service`], and
/// dispatches to [`oxploy_jobs::backup::run_backup`].
fn spawn_backup_job(
    state: AppState,
    backup: oxploy_infra::db::entities::backup::Model,
    database_type: &str,
    service_name: &str,
    database: &str,
) {
    let db = state.db.clone();
    let enc_key = state.encryption_key.clone();
    let destination_id = backup.destination_id.clone();
    let backup_id = backup.backup_id.clone();
    let app_name = backup.app_name.clone();
    let prefix = backup.prefix.clone();
    let keep_latest_count = backup.keep_latest_count;
    let backup_type_str =
        serde_json::to_string(&backup.backup_type).unwrap_or_else(|_| "database".to_owned());
    let database_type = database_type.to_owned();
    let service_name = service_name.to_owned();
    let database = database.to_owned();

    tokio::spawn(async move {
        // Load destination for S3 credentials.
        let destination = match find_destination_by_id(&db, &destination_id).await {
            Ok(Some(d)) => d,
            Ok(None) => {
                tracing::error!(backup_id = %backup_id, destination_id = %destination_id, "destination not found for backup");
                return;
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id, error = %e, "failed to load destination for backup");
                return;
            }
        };

        // Decrypt credentials.
        let access_key = match crypto::decrypt_value(enc_key.as_deref(), &destination.access_key) {
            Ok(k) => k,
            Err(e) => {
                tracing::error!(backup_id = %backup_id, error = %e, "failed to decrypt destination access key");
                return;
            }
        };
        let secret_key = match crypto::decrypt_value(
            enc_key.as_deref(),
            &destination.secret_access_key,
        ) {
            Ok(k) => k,
            Err(e) => {
                tracing::error!(backup_id = %backup_id, error = %e, "failed to decrypt destination secret key");
                return;
            }
        };

        let endpoint = if destination.endpoint.is_empty() {
            None
        } else {
            Some(destination.endpoint.as_str())
        };

        let s3 = match oxploy_infra::s3::S3Service::new(
            endpoint,
            &destination.region,
            &destination.bucket,
            &access_key,
            &secret_key,
        )
        .await
        {
            Ok(s3) => s3,
            Err(e) => {
                tracing::error!(backup_id = %backup_id, error = %e, "failed to create S3 client for backup");
                return;
            }
        };

        let job = oxploy_jobs::job::BackupJob {
            backup_id: backup_id.clone(),
            destination_id: destination_id.clone(),
            app_name: app_name.clone(),
            database_type: database_type.clone(),
            service_name: service_name.clone(),
            database: database.clone(),
            prefix: prefix.clone(),
            keep_latest_count,
            backup_type: backup_type_str,
        };

        match oxploy_jobs::backup::run_backup(&db, &s3, job).await {
            Ok(result) => {
                tracing::info!(
                    backup_id = %backup_id,
                    s3_key = %result.s3_key,
                    size_bytes = result.size_bytes,
                    "manual backup completed successfully"
                );
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id, error = %e, "manual backup job failed");
            }
        }
    });
}
