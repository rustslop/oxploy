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
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
use oxploy_infra::db::services::core::find_compose_by_id;
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id, find_libsql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};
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
            service_type: backup_type_to_str(m.backup_type).to_owned(),
            destination_id: m.destination_id,
            schedule: m.schedule,
            enabled: m.enabled.unwrap_or(false),
            database: m.database,
            prefix: m.prefix,
            keep_latest_count: m.keep_latest_count,
            database_type: database_type_to_str(m.database_type).to_owned(),
        }
    }
}

/// Scoping query for the backups list (J-17, run 6).
///
/// `app_name` and `destination_id` scope the list to one
/// service/destination instead of always returning every backup row;
/// without filters the behavior is unchanged.
#[derive(Debug, Deserialize)]
pub struct ListBackupsQuery {
    /// Scope to one service by its app name.
    pub app_name: Option<String>,
    /// Scope to one S3 destination.
    pub destination_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListBackupsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List backups, optionally scoped by app/destination.
#[instrument(skip_all)]
pub async fn list_backups(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListBackupsQuery>,
) -> Result<Json<PaginatedResponse<BackupResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;
    let params = query.pagination();
    let rows = if let Some(app_name) = query.app_name {
        oxploy_infra::db::entities::backup::Entity::find()
            .filter(oxploy_infra::db::entities::backup::Column::AppName.eq(app_name))
            .all(&state.db)
            .await?
    } else if let Some(destination_id) = query.destination_id {
        oxploy_infra::db::entities::backup::Entity::find()
            .filter(oxploy_infra::db::entities::backup::Column::DestinationId.eq(destination_id))
            .all(&state.db)
            .await?
    } else {
        oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::backup::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let total = rows.len();
    let items: Vec<BackupResponse> = rows.into_iter().map(BackupResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// J-34 (run 6): append a line to the backup's deployment log file,
/// creating parent directories as needed. The log file is created eagerly
/// when the backup task starts so `deployment.log_path` always points at a
/// real file (previously the path was recorded but the file never written).
/// Best-effort: I/O failures are WARN-logged, never abort the backup flow.
async fn append_backup_log(log_path: &str, line: &str) {
    if ensure_backup_log_parent_dir(log_path).await {
        write_backup_log_line(log_path, line).await;
    }
}

/// Create the parent directories of the backup log file; `false` on failure
/// (already WARN-logged).
async fn ensure_backup_log_parent_dir(log_path: &str) -> bool {
    let Some(parent) = std::path::Path::new(log_path).parent() else {
        return true;
    };
    match tokio::fs::create_dir_all(parent).await {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(log_path = %log_path, error = %e, "could not create backup log directory");
            false
        }
    }
}

/// Open (creating if needed) the backup log in append mode; `None` on
/// failure (already WARN-logged).
async fn open_backup_log(log_path: &str) -> Option<tokio::fs::File> {
    match tokio::fs::OpenOptions::new().create(true).append(true).open(log_path).await {
        Ok(f) => Some(f),
        Err(e) => {
            tracing::warn!(log_path = %log_path, error = %e, "could not open backup log file");
            None
        }
    }
}

/// Open (creating if needed) the backup log in append mode and write one
/// line; failures are WARN-logged and dropped.
async fn write_backup_log_line(log_path: &str, line: &str) {
    use tokio::io::AsyncWriteExt;
    let Some(mut file) = open_backup_log(log_path).await else { return };
    if let Err(e) = file.write_all(format!("{line}\n").as_bytes()).await {
        tracing::warn!(log_path = %log_path, error = %e, "could not write backup log line");
        return;
    }
    // F5a (run 6) flake fix: write_all does not guarantee the spawned
    // blocking write has landed (tokio fs in-flights writes); a reader
    // opening the file right after the append could miss the line. flush()
    // waits for the in-flight write, making appends deterministic.
    if let Err(e) = file.flush().await {
        tracing::warn!(log_path = %log_path, error = %e, "could not flush backup log line");
    }
}

/// J-34 (run 6): reconcile a failed manual backup — append the reason to the
/// deployment log AND persist it into `deployment.error_message` with status
/// `error`. Previously the row kept `error_message = NULL` (reason existed
/// only in the server log) and the early-return failure paths even skipped
/// the status update, leaving the deployment `running` forever.
async fn fail_backup_deployment(
    db: &sea_orm::DatabaseConnection,
    deployment_id: Option<&str>,
    log_path: &str,
    reason: &str,
) {
    tracing::error!(log_path = %log_path, reason = %reason, "manual backup failed");
    append_backup_log(log_path, &format!("Backup failed: {reason}")).await;
    if let Some(id) = deployment_id {
        if let Err(e) = oxploy_infra::db::services::core::update_deployment_status_with_error(
            db,
            id,
            oxploy_infra::db::entities::enums::DeploymentStatus::Error,
            Some(reason.to_owned()),
        )
        .await
        {
            tracing::warn!(deployment_id = %id, error = %e, "could not persist backup failure to deployment");
        }
    }
}

/// Request body for creating a backup.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    /// Upstream sends an empty string for compose/web-server backups; treat
    /// blank as "no linked engine entity".
    #[garde(length(max = 255))]
    pub service_id: String,
    #[garde(length(max = 255))]
    pub database: Option<String>,
    #[garde(length(max = 255))]
    pub schedule: Option<String>,
    /// Retention count; accepted under both the upstream `retention` name
    /// and the storage name `keep_latest_count` (databases-backups task 5).
    #[garde(skip)]
    #[serde(alias = "keep_latest_count", alias = "keepLatestCount")]
    pub retention: Option<i32>,
    /// Existing destination to back up to. When absent, inline S3
    /// credentials below are used to create one (databases-backups task 2).
    #[garde(skip)]
    pub destination_id: Option<String>,
    /// Target service inside the compose project (databases-backups task 11:
    /// compose dump mode targets `{app}_{service}_*` volumes only).
    #[garde(length(max = 255))]
    pub service_name: Option<String>,
    /// Opaque driver metadata persisted on the backup row (task 11:
    /// compose-DB dump credentials travel here, encrypted client-side).
    #[garde(skip)]
    pub metadata: Option<serde_json::Value>,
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

    let service_type = body.service_type.as_str();
    let (backup_type, database_type) = match service_type {
        "compose" => (BackupType::Compose, DatabaseType::WebServer),
        "web-server" => (BackupType::Database, DatabaseType::WebServer),
        "postgres" => (BackupType::Database, DatabaseType::Postgres),
        "mariadb" => (BackupType::Database, DatabaseType::Mariadb),
        "mysql" => (BackupType::Database, DatabaseType::Mysql),
        "mongo" => (BackupType::Database, DatabaseType::Mongo),
        "libsql" => (BackupType::Database, DatabaseType::Libsql),
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown service_type '{other}' (expected postgres, mariadb, mysql, mongo, libsql, compose or web-server)"
            )));
        }
    };

    // Judge databases-backups round 14 (LOW): reject invalid cron syntax at
    // request time — previously an unparseable schedule persisted with 200
    // and the backup silently never fired.
    if let Some(schedule) = body.schedule.as_deref().filter(|s| !s.trim().is_empty())
        && let Err(msg) = oxploy_jobs::scheduler::validate_cron_expression(schedule)
    {
        return Err(ApiError::BadRequest(msg));
    }

    // Destination resolution (databases-backups task 2): inline credentials
    // create a destination; otherwise an existing destination_id is required.
    // Judge round 14 (MEDIUM): destination-create + backup-create + the
    // second-pass FK write run in ONE transaction (CLAUDE.md hard rule 9) —
    // a mid-flow failure can no longer leave an orphan destination or a
    // backup row missing its FK columns.
    let txn = state.db.begin().await?;
    let destination_id = if body.bucket.as_deref().is_some_and(|b| !b.is_empty()) {
        let access_key = body.access_key.clone().unwrap_or_default();
        let secret_key = body.secret_key.clone().unwrap_or_default();
        if access_key.is_empty() || secret_key.is_empty() {
            return Err(ApiError::BadRequest(
                "bucket provided: access_key and secret_key are required".to_owned(),
            ));
        }
        let enc_access = crate::crypto::encrypt_value(state.encryption_key.as_deref(), &access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let enc_secret = crate::crypto::encrypt_value(state.encryption_key.as_deref(), &secret_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        // In-transaction insert (replicates create_destination — the service
        // takes &DatabaseConnection and cannot join this transaction).
        use oxploy_infra::db::entities::destination;
        let created = sea_orm::ActiveModelTrait::insert(
            destination::ActiveModel {
                destination_id: sea_orm::Set(ulid::Ulid::new().to_string()),
                name: sea_orm::Set(format!("{service_type}-backup-{}", body.service_id)),
                provider: sea_orm::Set(None),
                access_key: sea_orm::Set(enc_access),
                secret_access_key: sea_orm::Set(enc_secret),
                bucket: sea_orm::Set(body.bucket.clone().unwrap_or_default()),
                region: sea_orm::Set(body.region.clone().unwrap_or_else(|| "auto".to_owned())),
                endpoint: sea_orm::Set(body.endpoint.clone().unwrap_or_default()),
                additional_flags: sea_orm::Set(None),
                organization_id: sea_orm::Set(auth.resolve_organization_id(&state.db).await),
                created_at: sea_orm::Set(chrono::Utc::now().naive_utc()),
            },
            &txn,
        )
        .await?;
        created.destination_id
    } else if let Some(dest_id) = body.destination_id.as_deref().filter(|d| !d.is_empty()) {
        oxploy_infra::db::services::infra::find_destination_by_id(&state.db, dest_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("destination {dest_id} not found")))?
            .destination_id
    } else {
        return Err(ApiError::BadRequest(
            "either destination_id or inline bucket/access_key/secret_key credentials are required"
                .to_owned(),
        ));
    };

    // Resolve the linked engine entity: real app_name, service container
    // name, default database, and the engine FK column (task 2 — previously
    // destination_id was set to service_id and no FK column was written).
    let mut app_name = service_type.to_owned();
    let mut service_name = None;
    let mut database = body.database.clone().unwrap_or_default();
    let (postgres_id, mysql_id, mariadb_id, mongo_id, libsql_id, compose_id) = match service_type {
        "postgres" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                return Err(ApiError::BadRequest("service_id is required".to_owned()));
            }
            let pg = find_postgres_by_id(&state.db, id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
            app_name.clone_from(&pg.app_name);
            service_name = Some(pg.app_name);
            if database.is_empty() {
                database.clone_from(&pg.database_name);
            }
            (Some(pg.postgres_id), None, None, None, None, None)
        }
        "mysql" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                return Err(ApiError::BadRequest("service_id is required".to_owned()));
            }
            let m = find_mysql_by_id(&state.db, id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("mysql {id} not found")))?;
            app_name.clone_from(&m.app_name);
            service_name = Some(m.app_name);
            if database.is_empty() {
                database.clone_from(&m.database_name);
            }
            (None, Some(m.mysql_id), None, None, None, None)
        }
        "mariadb" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                return Err(ApiError::BadRequest("service_id is required".to_owned()));
            }
            let m = find_mariadb_by_id(&state.db, id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("mariadb {id} not found")))?;
            app_name.clone_from(&m.app_name);
            service_name = Some(m.app_name);
            if database.is_empty() {
                database.clone_from(&m.database_name);
            }
            (None, None, Some(m.mariadb_id), None, None, None)
        }
        "mongo" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                return Err(ApiError::BadRequest("service_id is required".to_owned()));
            }
            let m = find_mongo_by_id(&state.db, id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("mongo {id} not found")))?;
            app_name.clone_from(&m.app_name);
            service_name = Some(m.app_name);
            if database.is_empty() {
                database.clone_from(&m.name);
            }
            (None, None, None, Some(m.mongo_id), None, None)
        }
        "libsql" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                return Err(ApiError::BadRequest("service_id is required".to_owned()));
            }
            let m = find_libsql_by_id(&state.db, id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
            app_name.clone_from(&m.app_name);
            service_name = Some(m.app_name);
            if database.is_empty() {
                database.clone_from(&m.name);
            }
            (None, None, None, None, Some(m.libsql_id), None)
        }
        "compose" => {
            let id = body.service_id.trim();
            if id.is_empty() {
                (None, None, None, None, None, None)
            } else {
                match find_compose_by_id(&state.db, id).await? {
                    Some(c) => {
                        app_name.clone_from(&c.app_name);
                        (None, None, None, None, None, Some(c.compose_id))
                    }
                    None => {
                        return Err(ApiError::NotFound(format!("compose {id} not found")));
                    }
                }
            }
        }
        _ => (None, None, None, None, None, None),
    };

    // Single in-transaction insert with ALL columns (replicates
    // create_backup + the former second pass; judge round 14 MEDIUM).
    use oxploy_infra::db::entities::backup as backup_entity;
    if service_name.is_none() {
        service_name = body.service_name.clone().filter(|s| !s.is_empty());
    }
    let metadata = match body.metadata {
        Some(mut meta) => {
            // Security: a plaintext dump password inside metadata would sit
            // unencrypted in the backup row — encrypt it at rest (the job
            // side decrypts via the `enc:` prefix, see jobs::secrets).
            if let Some(pw) = meta.get("databasePassword").and_then(|v| v.as_str()) {
                let enc = crate::crypto::encrypt_value(state.encryption_key.as_deref(), pw)
                    .map_err(|e| ApiError::Internal(e.to_string()))?;
                if let Some(obj) = meta.as_object_mut() {
                    obj.insert("databasePassword".to_owned(), serde_json::Value::String(enc));
                }
            }
            Some(meta)
        }
        None => None,
    };
    let backup = sea_orm::ActiveModelTrait::insert(
        backup_entity::ActiveModel {
            backup_id: sea_orm::Set(ulid::Ulid::new().to_string()),
            app_name: sea_orm::Set(app_name.clone()),
            schedule: sea_orm::Set(body.schedule.clone().unwrap_or_default()),
            enabled: sea_orm::Set(Some(true)),
            database: sea_orm::Set(database),
            prefix: sea_orm::Set(String::new()),
            service_name: sea_orm::Set(service_name),
            destination_id: sea_orm::Set(destination_id),
            keep_latest_count: sea_orm::Set(body.retention),
            backup_type: sea_orm::Set(backup_type),
            database_type: sea_orm::Set(database_type),
            compose_id: sea_orm::Set(compose_id),
            postgres_id: sea_orm::Set(postgres_id),
            mariadb_id: sea_orm::Set(mariadb_id),
            mysql_id: sea_orm::Set(mysql_id),
            mongo_id: sea_orm::Set(mongo_id),
            libsql_id: sea_orm::Set(libsql_id),
            user_id: sea_orm::Set(None),
            metadata: sea_orm::Set(metadata),
            include_encryption_key: sea_orm::Set(true),
        },
        &txn,
    )
    .await?;
    txn.commit().await?;

    // Register the cron for scheduled backups (task 3).
    notify_scheduler_backup_upsert(&state, &backup).await;

    Ok(Json(BackupResponse::from(backup)))
}

/// Request body for updating a backup configuration
/// (databases-backups task 4).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBackupRequest {
    pub schedule: Option<String>,
    pub enabled: Option<bool>,
    #[serde(alias = "keepLatestCount")]
    pub keep_latest_count: Option<i32>,
    pub destination_id: Option<String>,
    pub prefix: Option<String>,
    pub database: Option<String>,
}

/// Update a backup configuration (schedule/enabled/retention/destination)
/// and reschedule the live cron (databases-backups task 4).
#[instrument(skip_all)]
pub async fn update_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateBackupRequest>,
) -> Result<Json<BackupResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Backup)?;
    let existing = find_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {id} not found")))?;

    if let Some(dest_id) = body.destination_id.as_deref().filter(|d| !d.is_empty()) {
        oxploy_infra::db::services::infra::find_destination_by_id(&state.db, dest_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("destination {dest_id} not found")))?;
    }

    // Judge databases-backups round 14 (LOW): same cron validation on update.
    if let Some(schedule) = body.schedule.as_deref().filter(|s| !s.trim().is_empty())
        && let Err(msg) = oxploy_jobs::scheduler::validate_cron_expression(schedule)
    {
        return Err(ApiError::BadRequest(msg));
    }

    let mut active: oxploy_infra::db::entities::backup::ActiveModel = existing.into();
    if let Some(schedule) = body.schedule {
        active.schedule = sea_orm::Set(schedule);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = sea_orm::Set(Some(enabled));
    }
    if let Some(keep) = body.keep_latest_count {
        active.keep_latest_count = sea_orm::Set(Some(keep));
    }
    if let Some(dest_id) = body.destination_id.filter(|d| !d.is_empty()) {
        active.destination_id = sea_orm::Set(dest_id);
    }
    if let Some(prefix) = body.prefix {
        active.prefix = sea_orm::Set(prefix);
    }
    if let Some(database) = body.database {
        active.database = sea_orm::Set(database);
    }
    use sea_orm::ActiveModelTrait;
    let updated = active.update(&state.db).await?;

    notify_scheduler_backup_upsert(&state, &updated).await;
    Ok(Json(BackupResponse::from(updated)))
}

/// Tell the scheduler a backup row changed (upsert or remove its cron).
async fn notify_scheduler_backup_upsert(
    state: &AppState,
    backup: &oxploy_infra::db::entities::backup::Model,
) {
    if let Some(ref scheduler) = state.scheduler {
        if let Err(e) = scheduler.upsert_backup_cron(backup).await {
            tracing::warn!(
                backup_id = %backup.backup_id,
                error = %e,
                "failed to notify scheduler of backup upsert"
            );
        }
    }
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
    let res = oxploy_infra::db::services::infra::delete_backup(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("backup {id} not found")));
    }
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.remove_backup_cron(&id).await
    {
        tracing::warn!(backup_id = %id, error = %e, "failed to notify scheduler of backup delete");
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for triggering a restore.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// Request body for a compose volume restore.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeRestoreRequest {
    /// Specific S3 key to restore. If empty, restores the latest backup.
    pub s3_key: Option<String>,
    /// Target volume name to restore into.
    pub volume_name: String,
}

/// Trigger a compose volume restore from S3.
///
/// POST /api/v1/backups/{id}/restore/compose
///
/// Downloads the tar archive from S3 and extracts it into the target
/// Docker volume using a helper container. Requires that no containers
/// are currently using the target volume.
#[instrument(skip_all)]
pub async fn restore_compose_volume(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
    Json(body): Json<ComposeRestoreRequest>,
) -> Result<Json<RestoreResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Backup)?;

    // Anti-traversal guard (same discipline as backup paths): the volume
    // name is interpolated into a `docker run -v {name}:/volume_data` mount,
    // so only Docker volume names ([A-Za-z0-9][A-Za-z0-9_.-]*) are accepted.
    if !is_valid_docker_volume_name(&body.volume_name) {
        return Err(ApiError::BadRequest(format!(
            "invalid volume name '{}': must start alphanumeric and contain only letters, digits, '_', '.' or '-'",
            body.volume_name
        )));
    }

    // 1. Load backup record
    let backup = find_backup_by_id(&state.db, &backup_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("backup {backup_id} not found")))?;

    if backup.compose_id.is_none() {
        return Err(ApiError::BadRequest("backup is not linked to a compose service".to_owned()));
    }

    // 2. Load destination for S3 config
    let destination =
        find_destination_by_id(&state.db, &backup.destination_id).await?.ok_or_else(|| {
            ApiError::NotFound(format!("destination {} not found", backup.destination_id))
        })?;

    // 3. Resolve the S3 key
    let s3_key = match body.s3_key {
        Some(key) if !key.is_empty() => key,
        _ => resolve_latest_s3_key(&state, &backup, &destination).await?,
    };

    // 4. Build and spawn the volume restore job
    let job = oxploy_jobs::job::VolumeRestoreJob {
        backup_id: backup.backup_id.clone(),
        destination_id: backup.destination_id.clone(),
        app_name: backup.app_name.clone(),
        prefix: backup.prefix.clone(),
        s3_key: s3_key.clone(),
        volume_name: body.volume_name.clone(),
        server_id: None,
        log_path: None,
    };

    let backup_id_clone = backup.backup_id.clone();
    let enc_key = state.encryption_key.clone();

    tokio::spawn(async move {
        let endpoint = if destination.endpoint.is_empty() {
            None
        } else {
            Some(destination.endpoint.as_str())
        };

        // Decrypt the S3 credentials before constructing the client — these
        // restore paths previously passed AES-GCM ciphertext straight to S3
        // (wiring-fixes task 11).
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

        match oxploy_infra::s3::S3Service::new(
            endpoint,
            &destination.region,
            &destination.bucket,
            &access_key,
            &secret_key,
        )
        .await
        {
            Ok(s3) => {
                if let Err(e) = oxploy_jobs::restore::run_volume_restore(&s3, job).await {
                    tracing::error!(backup_id = %backup_id_clone, error = %e, "volume restore job failed");
                }
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to create S3 client for volume restore");
            }
        }
    });

    Ok(Json(RestoreResponse {
        ok: true,
        backup_id: backup.backup_id,
        s3_key,
        message: format!("volume restore job started for {}", body.volume_name),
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

    let endpoint =
        if destination.endpoint.is_empty() { None } else { Some(destination.endpoint.as_str()) };

    let access_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.access_key)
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
        return Err(ApiError::NotFound(format!("no backup files found under S3 prefix {prefix}")));
    }

    keys.sort();
    let latest = keys
        .into_iter()
        .next_back()
        .unwrap_or_else(|| unreachable!("keys is non-empty after sort"));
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
    let database = pg.database_name;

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
    let database = mysql.database_name;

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
    let database = mariadb.database_name;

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
    let database = mongo.name;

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
    let database = libsql.name;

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

/// Request body for a web-server restore.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebServerRestoreRequest {
    /// Specific S3 key to restore. If empty, restores the latest backup.
    pub s3_key: Option<String>,
}

/// Trigger a web-server restore from S3.
///
/// POST /api/v1/backups/{id}/restore/webserver
///
/// Downloads the tar archive from S3 and extracts it into the data directory.
/// Restores Traefik configs, ACME certificates, and other web-server settings.
#[instrument(skip_all)]
pub async fn restore_webserver(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(backup_id): Path<String>,
    Json(body): Json<WebServerRestoreRequest>,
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

    // 3. Resolve the S3 key
    let s3_key = match body.s3_key {
        Some(key) if !key.is_empty() => key,
        _ => resolve_latest_s3_key(&state, &backup, &destination).await?,
    };

    // 4. Build and spawn the web-server restore job
    let data_dir = state.config.data_dir.clone();
    let job = oxploy_jobs::job::WebServerRestoreJob {
        backup_id: backup.backup_id.clone(),
        destination_id: backup.destination_id.clone(),
        app_name: backup.app_name.clone(),
        prefix: backup.prefix.clone(),
        s3_key: s3_key.clone(),
        data_dir,
        server_id: None,
    };

    let backup_id_clone = backup.backup_id.clone();
    let enc_key = state.encryption_key.clone();

    tokio::spawn(async move {
        let endpoint = if destination.endpoint.is_empty() {
            None
        } else {
            Some(destination.endpoint.as_str())
        };

        // Decrypt the S3 credentials before constructing the client — these
        // restore paths previously passed AES-GCM ciphertext straight to S3
        // (wiring-fixes task 11).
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

        match oxploy_infra::s3::S3Service::new(
            endpoint,
            &destination.region,
            &destination.bucket,
            &access_key,
            &secret_key,
        )
        .await
        {
            Ok(s3) => {
                if let Err(e) = oxploy_jobs::restore::run_webserver_restore(&s3, job).await {
                    tracing::error!(backup_id = %backup_id_clone, error = %e, "web-server restore job failed");
                }
            }
            Err(e) => {
                tracing::error!(backup_id = %backup_id_clone, error = %e, "failed to create S3 client for web-server restore");
            }
        }
    });

    Ok(Json(RestoreResponse {
        ok: true,
        backup_id: backup.backup_id,
        s3_key,
        message: "web-server restore job started".to_owned(),
    }))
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

    let objects = s3
        .list_objects_with_sizes(&base_prefix)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to list S3 objects: {e}")))?;

    // Apply search filter if provided.
    let search_term = params.search.as_deref().unwrap_or("").to_lowercase();
    let filtered: Vec<BackupFileEntry> = objects
        .iter()
        .filter(|obj| {
            if search_term.is_empty() {
                return true;
            }
            obj.key.to_lowercase().contains(&search_term)
        })
        .map(|obj| {
            let name = obj.key.rsplit('/').next().unwrap_or(obj.key.as_str()).to_owned();
            BackupFileEntry {
                path: obj.key.clone(),
                name,
                size: obj.size_bytes,
                is_dir: obj.key.ends_with('/'),
            }
        })
        .take(100)
        .collect();

    let total = objects.len();

    Ok(Json(ListBackupFilesResponse { files: filtered, total }))
}

// ---------------------------------------------------------------------------
// Restore with logs (stub — WebSocket log streaming is the real implementation)
// ---------------------------------------------------------------------------

/// Request body for a restore-with-logs operation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// Map a `BackupType` enum to its lowercase wire string.
///
/// `serde_json::to_string` yields quoted PascalCase (`"Compose"`), which
/// never matched the lowercase comparisons in the backup job — compose and
/// web-server backups fell through to `dump_database` and failed
/// (wiring-fixes task 9). Match on the enum instead.
fn backup_type_to_str(backup_type: BackupType) -> &'static str {
    match backup_type {
        BackupType::Compose => "compose",
        BackupType::Database => "database",
    }
}

/// Serialize a [`DatabaseType`] discriminant as a plain JSON string.
///
/// `serde_json::to_string` on a unit variant yields a quoted JSON literal
/// (e.g. the 11-char value `"WebServer"` with embedded quote characters),
/// which never matches client equality checks against the bare string.
fn database_type_to_str(database_type: DatabaseType) -> &'static str {
    match database_type {
        DatabaseType::Postgres => "Postgres",
        DatabaseType::Mariadb => "Mariadb",
        DatabaseType::Mysql => "Mysql",
        DatabaseType::Mongo => "Mongo",
        DatabaseType::WebServer => "WebServer",
        DatabaseType::Libsql => "Libsql",
    }
}

/// Validate a Docker volume name (anti-traversal for volume restores).
fn is_valid_docker_volume_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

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
    // Match on the enum, never serde_json::to_string (wiring-fixes task 9).
    // The web-server manual backup passes "web-server" as the database type
    // (there is no BackupType::WebServer variant) — propagate it so
    // run_backup dispatches to dump_webserver instead of dump_database
    // (judge wiring-fixes round 1, finding 1).
    let backup_type_str = if database_type == "web-server" {
        "web-server".to_owned()
    } else {
        backup_type_to_str(backup.backup_type).to_owned()
    };
    let database_type = database_type.to_owned();
    let service_name = service_name.to_owned();
    let database = database.to_owned();
    let data_dir = Some(state.config.data_dir.clone());
    // J-34 (run 6): computed once and used for BOTH the deployment row and
    // the actual log file the task writes, so they can never diverge.
    let log_path = format!(
        "{}/logs/backups/{backup_id}.log",
        data_dir.as_deref().unwrap_or("/var/lib/oxploy")
    );

    tokio::spawn(async move {
        // J-34 (run 6): create the log file eagerly so the recorded
        // `deployment.log_path` points at a real file from the start.
        append_backup_log(&log_path, &format!("Backup started: {app_name} ({database_type})"))
            .await;

        // Deployment audit record so manual backups surface in the
        // deployments UI (databases-backups task 10).
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &db,
            format!("Backup: {app_name}"),
            log_path.clone(),
            None,
            None,
        )
        .await
        .ok();
        let deployment_id = deployment.as_ref().map(|d| d.deployment_id.clone());

        // Resolve the engine credentials for the dump command
        // (wiring-fixes task 10: pg_dump -U postgres / mysqldump without a
        // password were hardcoded).
        let (database_user, database_password) = match resolve_database_credentials(
            &db,
            &backup,
            enc_key.as_deref(),
        )
        .await
        {
            Ok((_, user, password)) => (Some(user), Some(password)),
            Err(e) => {
                tracing::warn!(
                    backup_id = %backup_id,
                    error = ?e,
                    "could not resolve database credentials for backup, using container defaults"
                );
                (None, None)
            }
        };
        // Load destination for S3 credentials.
        let destination = match find_destination_by_id(&db, &destination_id).await {
            Ok(Some(d)) => d,
            Ok(None) => {
                fail_backup_deployment(
                    &db,
                    deployment_id.as_deref(),
                    &log_path,
                    "destination not found",
                )
                .await;
                return;
            }
            Err(e) => {
                fail_backup_deployment(
                    &db,
                    deployment_id.as_deref(),
                    &log_path,
                    &format!("failed to load destination: {e}"),
                )
                .await;
                return;
            }
        };

        // Decrypt credentials.
        let access_key = match crypto::decrypt_value(enc_key.as_deref(), &destination.access_key) {
            Ok(k) => k,
            Err(e) => {
                fail_backup_deployment(
                    &db,
                    deployment_id.as_deref(),
                    &log_path,
                    &format!("failed to decrypt destination access key: {e}"),
                )
                .await;
                return;
            }
        };
        let secret_key =
            match crypto::decrypt_value(enc_key.as_deref(), &destination.secret_access_key) {
                Ok(k) => k,
                Err(e) => {
                    fail_backup_deployment(
                        &db,
                        deployment_id.as_deref(),
                        &log_path,
                        &format!("failed to decrypt destination secret key: {e}"),
                    )
                    .await;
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
                fail_backup_deployment(
                    &db,
                    deployment_id.as_deref(),
                    &log_path,
                    &format!("failed to create S3 client: {e}"),
                )
                .await;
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
            database_user,
            database_password,
            data_dir,
            include_encryption_key: backup.include_encryption_key,
        };

        let outcome = oxploy_jobs::backup::run_backup(&db, &s3, job).await;
        match outcome {
            Ok(result) => {
                append_backup_log(
                    &log_path,
                    &format!(
                        "Backup completed: key={}, {} bytes",
                        result.s3_key, result.size_bytes
                    ),
                )
                .await;
                if let Some(ref id) = deployment_id {
                    let _ = oxploy_infra::db::services::core::update_deployment_status(
                        &db,
                        id,
                        oxploy_infra::db::entities::enums::DeploymentStatus::Done,
                    )
                    .await;
                }
                tracing::info!(
                    backup_id = %backup_id,
                    s3_key = %result.s3_key,
                    size_bytes = result.size_bytes,
                    "manual backup completed successfully"
                );
            }
            Err(e) => {
                fail_backup_deployment(&db, deployment_id.as_deref(), &log_path, &format!("{e}"))
                    .await;
            }
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn backup_response_from_model_serializes_database_type_as_plain_string() {
        use oxploy_infra::db::entities::backup::Model;
        for ty in [
            DatabaseType::Postgres,
            DatabaseType::Mariadb,
            DatabaseType::Mysql,
            DatabaseType::Mongo,
            DatabaseType::WebServer,
            DatabaseType::Libsql,
        ] {
            let m = Model {
                backup_id: "bk_1".into(),
                app_name: "app".into(),
                schedule: "* * * * *".into(),
                enabled: Some(true),
                database: "db".into(),
                prefix: String::new(),
                service_name: None,
                destination_id: "dest".into(),
                keep_latest_count: None,
                backup_type: BackupType::Database,
                database_type: ty,
                compose_id: None,
                postgres_id: None,
                mariadb_id: None,
                mysql_id: None,
                mongo_id: None,
                libsql_id: None,
                user_id: None,
                metadata: None,
                include_encryption_key: false,
            };
            let json = serde_json::to_value(BackupResponse::from(m)).unwrap();
            let s = json["database_type"].as_str().expect("plain string");
            assert_eq!(s, database_type_to_str(ty));
            assert!(!s.starts_with('"'), "must not embed quote characters");
        }
        // The exact value the admin UI filters on (WebServer.svelte).
        assert_eq!(database_type_to_str(DatabaseType::WebServer), "WebServer");
    }

    // =========================================================================
    // BackupResponse (Serialize)
    // =========================================================================

    #[test]
    fn update_backup_request_accepts_storage_and_camel_names() {
        let storage: UpdateBackupRequest =
            serde_json::from_str(r#"{"keep_latest_count": 3}"#).unwrap();
        assert_eq!(storage.keep_latest_count, Some(3));
        let camel: UpdateBackupRequest = serde_json::from_str(r#"{"keepLatestCount": 5}"#).unwrap();
        assert_eq!(camel.keep_latest_count, Some(5));
    }

    #[test]
    fn create_backup_request_accepts_retention_aliases() {
        let storage: CreateBackupRequest =
            serde_json::from_str(r#"{"service_type":"postgres","service_id":"x","retention":4}"#)
                .unwrap();
        assert_eq!(storage.retention, Some(4));
        let keep: CreateBackupRequest = serde_json::from_str(
            r#"{"service_type":"postgres","service_id":"x","keep_latest_count":9}"#,
        )
        .unwrap();
        assert_eq!(keep.retention, Some(9));
    }

    #[test]
    fn docker_volume_name_guard() {
        assert!(is_valid_docker_volume_name("myapp_web_data"));
        assert!(is_valid_docker_volume_name("a-b.c_d"));
        assert!(!is_valid_docker_volume_name("")); // empty
        assert!(!is_valid_docker_volume_name("/etc/passwd"));
        assert!(!is_valid_docker_volume_name("../escape"));
        assert!(!is_valid_docker_volume_name("-leading"));
    }

    #[test]
    fn backup_response_serialize_full() {
        let resp = BackupResponse {
            id: "bk_abc123".to_string(),
            app_name: "my-app".to_string(),
            service_type: "postgres".to_string(),
            destination_id: "dest_001".to_string(),
            schedule: "0 2 * * *".to_string(),
            enabled: true,
            database: "mydb".to_string(),
            prefix: "prod".to_string(),
            keep_latest_count: Some(7),
            database_type: "postgres".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "bk_abc123");
        assert_eq!(json["app_name"], "my-app");
        assert_eq!(json["service_type"], "postgres");
        assert_eq!(json["destination_id"], "dest_001");
        assert_eq!(json["schedule"], "0 2 * * *");
        assert_eq!(json["enabled"], true);
        assert_eq!(json["database"], "mydb");
        assert_eq!(json["prefix"], "prod");
        assert_eq!(json["keep_latest_count"], 7);
        assert_eq!(json["database_type"], "postgres");
    }

    #[test]
    fn backup_response_serialize_keep_latest_none() {
        let resp = BackupResponse {
            id: "bk_none".to_string(),
            app_name: "app".to_string(),
            service_type: "mysql".to_string(),
            destination_id: "dest_002".to_string(),
            schedule: String::new(),
            enabled: false,
            database: "db".to_string(),
            prefix: String::new(),
            keep_latest_count: None,
            database_type: "mysql".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["keep_latest_count"], serde_json::Value::Null);
    }

    #[test]
    fn backup_response_serialize_empty_strings() {
        let resp = BackupResponse {
            id: String::new(),
            app_name: String::new(),
            service_type: String::new(),
            destination_id: String::new(),
            schedule: String::new(),
            enabled: false,
            database: String::new(),
            prefix: String::new(),
            keep_latest_count: None,
            database_type: String::new(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "");
        assert_eq!(json["enabled"], false);
    }

    #[test]
    fn backup_response_serialize_roundtrip() {
        let resp = BackupResponse {
            id: "bk_rt".to_string(),
            app_name: "rt-app".to_string(),
            service_type: "mongo".to_string(),
            destination_id: "dest_rt".to_string(),
            schedule: "0 0 * * 0".to_string(),
            enabled: true,
            database: "mongodb".to_string(),
            prefix: "staging".to_string(),
            keep_latest_count: Some(3),
            database_type: "mongo".to_string(),
        };
        let serialized = serde_json::to_string(&resp).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["id"], "bk_rt");
        assert_eq!(deserialized["app_name"], "rt-app");
        assert_eq!(deserialized["enabled"], true);
        assert_eq!(deserialized["keep_latest_count"], 3);
    }

    // =========================================================================
    // CreateBackupRequest (Deserialize + Validate)
    // =========================================================================

    #[test]
    fn create_backup_request_deserialize_all_fields() {
        let json = r#"{
            "service_type": "postgres",
            "service_id": "srv_001",
            "database": "mydb",
            "schedule": "0 2 * * *",
            "retention": 7,
            "bucket": "my-bucket",
            "access_key": "AKIA...",
            "secret_key": "SECRET...",
            "endpoint": "https://s3.example.com",
            "region": "us-east-1"
        }"#;
        let req: CreateBackupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.service_type, "postgres");
        assert_eq!(req.service_id, "srv_001");
        assert_eq!(req.database.as_deref(), Some("mydb"));
        assert_eq!(req.schedule.as_deref(), Some("0 2 * * *"));
        assert_eq!(req.retention, Some(7));
        assert_eq!(req.bucket.as_deref(), Some("my-bucket"));
        assert_eq!(req.access_key.as_deref(), Some("AKIA..."));
        assert_eq!(req.secret_key.as_deref(), Some("SECRET..."));
        assert_eq!(req.endpoint.as_deref(), Some("https://s3.example.com"));
        assert_eq!(req.region.as_deref(), Some("us-east-1"));
    }

    #[test]
    fn create_backup_request_deserialize_minimal() {
        let json = r#"{"service_type": "compose", "service_id": "srv_002"}"#;
        let req: CreateBackupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.service_type, "compose");
        assert_eq!(req.service_id, "srv_002");
        assert!(req.database.is_none());
        assert!(req.schedule.is_none());
        assert!(req.retention.is_none());
        assert!(req.bucket.is_none());
        assert!(req.access_key.is_none());
        assert!(req.secret_key.is_none());
        assert!(req.endpoint.is_none());
        assert!(req.region.is_none());
    }

    #[test]
    fn create_backup_request_deserialize_optional_fields_null() {
        let json = r#"{
            "service_type": "mysql",
            "service_id": "srv_003",
            "database": null,
            "schedule": null,
            "retention": null,
            "bucket": null,
            "access_key": null,
            "secret_key": null,
            "endpoint": null,
            "region": null
        }"#;
        let req: CreateBackupRequest = serde_json::from_str(json).unwrap();
        assert!(req.database.is_none());
        assert!(req.schedule.is_none());
        assert!(req.retention.is_none());
        assert!(req.bucket.is_none());
    }

    #[test]
    fn create_backup_request_deserialize_missing_service_type_fails() {
        let json = r#"{"service_id": "srv_004"}"#;
        let result = serde_json::from_str::<CreateBackupRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn create_backup_request_deserialize_missing_service_id_fails() {
        let json = r#"{"service_type": "postgres"}"#;
        let result = serde_json::from_str::<CreateBackupRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn create_backup_request_deserialize_empty_json_fails() {
        let result = serde_json::from_str::<CreateBackupRequest>("{}");
        assert!(result.is_err());
    }

    #[test]
    fn create_backup_request_deserialize_invalid_json_fails() {
        let result = serde_json::from_str::<CreateBackupRequest>("not json");
        assert!(result.is_err());
    }

    #[test]
    fn create_backup_request_deserialize_extra_fields_rejected() {
        let json = r#"{"service_type": "mongo", "service_id": "srv_005", "unexpected": true}"#;
        assert!(serde_json::from_str::<CreateBackupRequest>(json).is_err());
    }

    #[test]
    fn create_backup_request_validate_ok() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "srv_001".to_string(),
            database: Some("mydb".to_string()),
            schedule: Some("0 2 * * *".to_string()),
            retention: Some(7),
            bucket: Some("bucket".to_string()),
            access_key: Some("key".to_string()),
            secret_key: Some("secret".to_string()),
            endpoint: Some("https://s3.example.com".to_string()),
            region: Some("us-east-1".to_string()),
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_backup_request_validate_empty_service_type_fails() {
        let req = CreateBackupRequest {
            service_type: String::new(),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_backup_request_validate_empty_service_id_allowed() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: String::new(),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        // databases-backups task 2: empty service_id is now VALID — upstream
        // sends "" for compose/web-server backups (no linked engine entity).
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_backup_request_validate_service_type_too_long_fails() {
        let req = CreateBackupRequest {
            service_type: "a".repeat(256),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_backup_request_validate_service_type_at_boundary_passes() {
        let req = CreateBackupRequest {
            service_type: "a".repeat(255),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_backup_request_validate_service_id_at_boundary_passes() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "a".repeat(255),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_backup_request_validate_database_too_long_fails() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "srv_001".to_string(),
            database: Some("a".repeat(256)),
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_backup_request_validate_schedule_too_long_fails() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: Some("a".repeat(256)),
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_backup_request_validate_endpoint_too_long_fails() {
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: None,
            retention: None,
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: Some("a".repeat(1001)),
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_backup_request_validate_retention_skip() {
        // retention has #[garde(skip)] so any value passes
        let req = CreateBackupRequest {
            service_type: "postgres".to_string(),
            service_id: "srv_001".to_string(),
            database: None,
            schedule: None,
            retention: Some(-999),
            bucket: None,
            access_key: None,
            secret_key: None,
            endpoint: None,
            region: None,
            destination_id: None,
            service_name: None,
            metadata: None,
        };
        assert!(req.validate().is_ok());
    }

    // =========================================================================
    // RestoreBackupRequest (Deserialize)
    // =========================================================================

    #[test]
    fn restore_backup_request_deserialize_with_key() {
        let json = r#"{"s3_key": "backups/myapp/20250101_120000.dump"}"#;
        let req: RestoreBackupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.s3_key.as_deref(), Some("backups/myapp/20250101_120000.dump"));
    }

    #[test]
    fn restore_backup_request_deserialize_empty_object() {
        let req: RestoreBackupRequest = serde_json::from_str("{}").unwrap();
        assert!(req.s3_key.is_none());
    }

    #[test]
    fn restore_backup_request_deserialize_null_key() {
        let json = r#"{"s3_key": null}"#;
        let req: RestoreBackupRequest = serde_json::from_str(json).unwrap();
        assert!(req.s3_key.is_none());
    }

    #[test]
    fn restore_backup_request_deserialize_empty_string_key() {
        let json = r#"{"s3_key": ""}"#;
        let req: RestoreBackupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.s3_key.as_deref(), Some(""));
    }

    #[test]
    fn restore_backup_request_deserialize_invalid_json_fails() {
        let result = serde_json::from_str::<RestoreBackupRequest>("not json");
        assert!(result.is_err());
    }

    // =========================================================================
    // RestoreResponse (Serialize)
    // =========================================================================

    #[test]
    fn restore_response_serialize_full() {
        let resp = RestoreResponse {
            ok: true,
            backup_id: "bk_001".to_string(),
            s3_key: "backups/myapp/20250101_120000.dump".to_string(),
            message: "restore job started".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["backup_id"], "bk_001");
        assert_eq!(json["s3_key"], "backups/myapp/20250101_120000.dump");
        assert_eq!(json["message"], "restore job started");
    }

    #[test]
    fn restore_response_serialize_failed() {
        let resp = RestoreResponse {
            ok: false,
            backup_id: "bk_002".to_string(),
            s3_key: String::new(),
            message: "restore failed".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(json["s3_key"], "");
    }

    #[test]
    fn restore_response_serialize_roundtrip() {
        let resp = RestoreResponse {
            ok: true,
            backup_id: "bk_rt".to_string(),
            s3_key: "backups/prod/db.dump".to_string(),
            message: "ok".to_string(),
        };
        let serialized = serde_json::to_string(&resp).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["ok"], true);
        assert_eq!(deserialized["backup_id"], "bk_rt");
        assert_eq!(deserialized["s3_key"], "backups/prod/db.dump");
    }

    // =========================================================================
    // ManualBackupResponse (Serialize)
    // =========================================================================

    #[test]
    fn manual_backup_response_serialize_success() {
        let resp =
            ManualBackupResponse { ok: true, message: "postgres backup job started".to_string() };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["message"], "postgres backup job started");
    }

    #[test]
    fn manual_backup_response_serialize_only_has_ok_and_message() {
        let resp = ManualBackupResponse { ok: false, message: "error".to_string() };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
        assert!(json.get("ok").is_some());
        assert!(json.get("message").is_some());
    }

    #[test]
    fn manual_backup_response_serialize_empty_message() {
        let resp = ManualBackupResponse { ok: true, message: String::new() };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["message"], "");
    }

    #[test]
    fn manual_backup_response_serialize_roundtrip() {
        let resp =
            ManualBackupResponse { ok: true, message: "mongo backup job started".to_string() };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["message"], "mongo backup job started");
    }

    // =========================================================================
    // ListBackupFilesParams (Deserialize)
    // =========================================================================

    #[test]
    fn list_backup_files_params_deserialize_with_search() {
        let json = r#"{"search": "postgres", "server_id": "srv_remote"}"#;
        let req: ListBackupFilesParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.search.as_deref(), Some("postgres"));
        assert_eq!(req.server_id.as_deref(), Some("srv_remote"));
    }

    #[test]
    fn list_backup_files_params_deserialize_empty_object() {
        let req: ListBackupFilesParams = serde_json::from_str("{}").unwrap();
        assert!(req.search.is_none());
        assert!(req.server_id.is_none());
    }

    #[test]
    fn list_backup_files_params_deserialize_null_fields() {
        let json = r#"{"search": null, "server_id": null}"#;
        let req: ListBackupFilesParams = serde_json::from_str(json).unwrap();
        assert!(req.search.is_none());
        assert!(req.server_id.is_none());
    }

    #[test]
    fn list_backup_files_params_deserialize_only_search() {
        let json = r#"{"search": "mongo"}"#;
        let req: ListBackupFilesParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.search.as_deref(), Some("mongo"));
        assert!(req.server_id.is_none());
    }

    #[test]
    fn list_backup_files_params_deserialize_only_server_id() {
        let json = r#"{"server_id": "srv_001"}"#;
        let req: ListBackupFilesParams = serde_json::from_str(json).unwrap();
        assert!(req.search.is_none());
        assert_eq!(req.server_id.as_deref(), Some("srv_001"));
    }

    #[test]
    fn list_backup_files_params_deserialize_empty_search() {
        let json = r#"{"search": ""}"#;
        let req: ListBackupFilesParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.search.as_deref(), Some(""));
    }

    #[test]
    fn list_backup_files_params_deserialize_invalid_json_fails() {
        let result = serde_json::from_str::<ListBackupFilesParams>("not json");
        assert!(result.is_err());
    }

    // =========================================================================
    // BackupFileEntry (Serialize)
    // =========================================================================

    #[test]
    fn backup_file_entry_serialize_file() {
        let entry = BackupFileEntry {
            path: "backups/myapp/postgres/20250101_120000.dump".to_string(),
            name: "20250101_120000.dump".to_string(),
            size: 1024,
            is_dir: false,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["path"], "backups/myapp/postgres/20250101_120000.dump");
        assert_eq!(json["name"], "20250101_120000.dump");
        assert_eq!(json["size"], 1024);
        assert_eq!(json["is_dir"], false);
    }

    #[test]
    fn backup_file_entry_serialize_directory() {
        let entry = BackupFileEntry {
            path: "backups/myapp/".to_string(),
            name: "myapp".to_string(),
            size: 0,
            is_dir: true,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["is_dir"], true);
        assert_eq!(json["size"], 0);
    }

    #[test]
    fn backup_file_entry_serialize_empty_strings() {
        let entry =
            BackupFileEntry { path: String::new(), name: String::new(), size: 0, is_dir: false };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["path"], "");
        assert_eq!(json["name"], "");
    }

    #[test]
    fn backup_file_entry_serialize_large_size() {
        let entry = BackupFileEntry {
            path: "big.dump".to_string(),
            name: "big.dump".to_string(),
            size: u64::MAX,
            is_dir: false,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(json["size"], u64::MAX);
    }

    #[test]
    fn backup_file_entry_serialize_roundtrip() {
        let entry = BackupFileEntry {
            path: "a/b/c.dump".to_string(),
            name: "c.dump".to_string(),
            size: 4096,
            is_dir: false,
        };
        let serialized = serde_json::to_string(&entry).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["path"], "a/b/c.dump");
        assert_eq!(deserialized["name"], "c.dump");
        assert_eq!(deserialized["size"], 4096);
    }

    // =========================================================================
    // ListBackupFilesResponse (Serialize)
    // =========================================================================

    #[test]
    fn list_backup_files_response_serialize_with_files() {
        let resp = ListBackupFilesResponse {
            files: vec![
                BackupFileEntry {
                    path: "backups/app/a.dump".to_string(),
                    name: "a.dump".to_string(),
                    size: 100,
                    is_dir: false,
                },
                BackupFileEntry {
                    path: "backups/app/".to_string(),
                    name: "app".to_string(),
                    size: 0,
                    is_dir: true,
                },
            ],
            total: 15,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["files"].as_array().unwrap().len(), 2);
        assert_eq!(json["total"], 15);
        assert_eq!(json["files"][0]["name"], "a.dump");
        assert_eq!(json["files"][1]["is_dir"], true);
    }

    #[test]
    fn list_backup_files_response_serialize_empty_files() {
        let resp = ListBackupFilesResponse { files: vec![], total: 0 };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["files"].as_array().unwrap().len(), 0);
        assert_eq!(json["total"], 0);
    }

    #[test]
    fn list_backup_files_response_serialize_truncated() {
        // total > files.len() indicates truncation
        let resp = ListBackupFilesResponse {
            files: vec![BackupFileEntry {
                path: "a".to_string(),
                name: "a".to_string(),
                size: 1,
                is_dir: false,
            }],
            total: 500,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["files"].as_array().unwrap().len(), 1);
        assert_eq!(json["total"], 500);
    }

    #[test]
    fn list_backup_files_response_serialize_roundtrip() {
        let resp = ListBackupFilesResponse {
            files: vec![BackupFileEntry {
                path: "x/y".to_string(),
                name: "y".to_string(),
                size: 42,
                is_dir: false,
            }],
            total: 1,
        };
        let serialized = serde_json::to_string(&resp).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["files"][0]["size"], 42);
        assert_eq!(deserialized["total"], 1);
    }

    // =========================================================================
    // RestoreWithLogsRequest (Deserialize)
    // =========================================================================

    #[test]
    fn restore_with_logs_request_deserialize_all_fields() {
        let json = r#"{
            "backup_file": "backups/app/20250101.dump",
            "database_type": "postgres",
            "backup_type": "database",
            "database_id": "pg_001"
        }"#;
        let req: RestoreWithLogsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.backup_file, "backups/app/20250101.dump");
        assert_eq!(req.database_type.as_deref(), Some("postgres"));
        assert_eq!(req.backup_type.as_deref(), Some("database"));
        assert_eq!(req.database_id.as_deref(), Some("pg_001"));
    }

    #[test]
    fn restore_with_logs_request_deserialize_minimal() {
        let json = r#"{"backup_file": "backups/app/dump.sql"}"#;
        let req: RestoreWithLogsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.backup_file, "backups/app/dump.sql");
        assert!(req.database_type.is_none());
        assert!(req.backup_type.is_none());
        assert!(req.database_id.is_none());
    }

    #[test]
    fn restore_with_logs_request_deserialize_optional_null() {
        let json = r#"{
            "backup_file": "f.dump",
            "database_type": null,
            "backup_type": null,
            "database_id": null
        }"#;
        let req: RestoreWithLogsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.backup_file, "f.dump");
        assert!(req.database_type.is_none());
        assert!(req.backup_type.is_none());
        assert!(req.database_id.is_none());
    }

    #[test]
    fn restore_with_logs_request_deserialize_missing_backup_file_fails() {
        let json = r#"{"database_type": "postgres"}"#;
        let result = serde_json::from_str::<RestoreWithLogsRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn restore_with_logs_request_deserialize_empty_json_fails() {
        let result = serde_json::from_str::<RestoreWithLogsRequest>("{}");
        assert!(result.is_err());
    }

    #[test]
    fn restore_with_logs_request_deserialize_invalid_json_fails() {
        let result = serde_json::from_str::<RestoreWithLogsRequest>("not json");
        assert!(result.is_err());
    }

    #[test]
    fn restore_with_logs_request_deserialize_extra_fields_rejected() {
        let json = r#"{"backup_file": "f.dump", "unknown_field": 123}"#;
        assert!(serde_json::from_str::<RestoreWithLogsRequest>(json).is_err());
    }

    #[test]
    fn restore_with_logs_request_deserialize_empty_backup_file() {
        let json = r#"{"backup_file": ""}"#;
        let req: RestoreWithLogsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.backup_file, "");
    }

    // =========================================================================
    // RestoreWithLogsResponse (Serialize)
    // =========================================================================

    #[test]
    fn restore_with_logs_response_serialize_success() {
        let resp = RestoreWithLogsResponse {
            ok: true,
            backup_id: "bk_001".to_string(),
            message: "restore job started for postgres".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["ok"], true);
        assert_eq!(json["backup_id"], "bk_001");
        assert_eq!(json["message"], "restore job started for postgres");
    }

    #[test]
    fn restore_with_logs_response_serialize_only_has_three_fields() {
        let resp = RestoreWithLogsResponse {
            ok: false,
            backup_id: "bk_002".to_string(),
            message: "failed".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 3);
        assert!(json.get("ok").is_some());
        assert!(json.get("backup_id").is_some());
        assert!(json.get("message").is_some());
    }

    #[test]
    fn restore_with_logs_response_serialize_roundtrip() {
        let resp = RestoreWithLogsResponse {
            ok: true,
            backup_id: "bk_rt".to_string(),
            message: "restore job started for mongo".to_string(),
        };
        let serialized = serde_json::to_string(&resp).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["ok"], true);
        assert_eq!(deserialized["backup_id"], "bk_rt");
        assert_eq!(deserialized["message"], "restore job started for mongo");
    }

    // =========================================================================
    // Cross-cutting edge cases
    // =========================================================================

    #[test]
    fn all_request_types_reject_null_body() {
        assert!(serde_json::from_str::<CreateBackupRequest>("null").is_err());
        assert!(serde_json::from_str::<RestoreBackupRequest>("null").is_err());
        assert!(serde_json::from_str::<ListBackupFilesParams>("null").is_err());
        assert!(serde_json::from_str::<RestoreWithLogsRequest>("null").is_err());
    }

    #[test]
    fn all_request_types_reject_array_body() {
        assert!(serde_json::from_str::<CreateBackupRequest>("[]").is_err());
        assert!(serde_json::from_str::<RestoreBackupRequest>("[]").is_err());
        assert!(serde_json::from_str::<ListBackupFilesParams>("[]").is_err());
        assert!(serde_json::from_str::<RestoreWithLogsRequest>("[]").is_err());
    }

    #[test]
    fn response_types_produce_valid_json() {
        let backup = serde_json::to_value(BackupResponse {
            id: "1".into(),
            app_name: "a".into(),
            service_type: "t".into(),
            destination_id: "d".into(),
            schedule: "s".into(),
            enabled: true,
            database: "db".into(),
            prefix: "p".into(),
            keep_latest_count: Some(5),
            database_type: "dt".into(),
        })
        .unwrap();
        assert!(backup.is_object());

        let restore = serde_json::to_value(RestoreResponse {
            ok: true,
            backup_id: "1".into(),
            s3_key: "k".into(),
            message: "m".into(),
        })
        .unwrap();
        assert!(restore.is_object());

        let manual =
            serde_json::to_value(ManualBackupResponse { ok: true, message: "m".into() }).unwrap();
        assert!(manual.is_object());

        let file_entry = serde_json::to_value(BackupFileEntry {
            path: "p".into(),
            name: "n".into(),
            size: 0,
            is_dir: false,
        })
        .unwrap();
        assert!(file_entry.is_object());

        let list_resp =
            serde_json::to_value(ListBackupFilesResponse { files: vec![], total: 0 }).unwrap();
        assert!(list_resp.is_object());

        let restore_logs = serde_json::to_value(RestoreWithLogsResponse {
            ok: true,
            backup_id: "1".into(),
            message: "m".into(),
        })
        .unwrap();
        assert!(restore_logs.is_object());
    }

    // =========================================================================
    // ComposeRestoreRequest (Deserialize)
    // =========================================================================

    #[test]
    fn compose_restore_request_deserialize_full() {
        let raw =
            r#"{"volume_name":"my-compose_data","s3_key":"backups/app/compose/20250101.tar"}"#;
        let req: ComposeRestoreRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.volume_name, "my-compose_data");
        assert_eq!(req.s3_key.as_deref(), Some("backups/app/compose/20250101.tar"));
    }

    #[test]
    fn compose_restore_request_deserialize_no_s3_key() {
        let raw = r#"{"volume_name":"my-compose_data"}"#;
        let req: ComposeRestoreRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.volume_name, "my-compose_data");
        assert!(req.s3_key.is_none());
    }

    #[test]
    fn compose_restore_request_deserialize_empty_s3_key() {
        let raw = r#"{"volume_name":"vol1","s3_key":""}"#;
        let req: ComposeRestoreRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.volume_name, "vol1");
        assert_eq!(req.s3_key.as_deref(), Some(""));
    }

    // =========================================================================
    // WebServerRestoreRequest (Deserialize)
    // =========================================================================

    #[test]
    fn webserver_restore_request_deserialize_full() {
        let raw = r#"{"s3_key":"backups/dokploy/web-server/20250101.tar"}"#;
        let req: WebServerRestoreRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.s3_key.as_deref(), Some("backups/dokploy/web-server/20250101.tar"));
    }

    #[test]
    fn webserver_restore_request_deserialize_no_key() {
        let raw = r#"{}"#;
        let req: WebServerRestoreRequest = serde_json::from_str(raw).unwrap();
        assert!(req.s3_key.is_none());
    }

    // =========================================================================
    // J-34 (run 6): backup log file is real
    // =========================================================================

    /// The deployment `log_path` must point at a file that actually exists.
    /// `append_backup_log` creates parent dirs + the file itself and appends.
    #[tokio::test]
    async fn append_backup_log_creates_real_log_file() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("logs").join("backups").join("bk_j34.log");
        let log_str = log_path.to_str().unwrap();
        assert!(!log_path.exists(), "precondition: file absent");

        append_backup_log(log_str, "Backup started: j34-app (postgres)").await;
        append_backup_log(log_str, "Backup failed: destination not found").await;

        let content = std::fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("Backup started: j34-app (postgres)"), "content: {content}");
        assert!(content.contains("Backup failed: destination not found"), "content: {content}");
    }
}
