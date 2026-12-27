//! Volume backup configuration endpoints.

#![allow(missing_docs, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{JobKind, ServiceType};
use oxploy_infra::db::entities::{volume_backup, volume_backup_execution};
use oxploy_infra::s3::{LocalStore, ObjectStore, S3Service};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for volume backup resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
    /// Optional second S3 destination that receives a copy after the primary upload (BAK-013).
    pub replica_destination_id: Option<String>,
    /// When this volume backup last completed successfully, as RFC 3339 (BAK-014).
    pub last_success_at: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::volume_backup::Model> for VolumeBackupResponse {
    fn from(m: oxploy_infra::db::entities::volume_backup::Model) -> Self {
        let last_success_at = m.last_success_at.map(|at| {
            at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
        });
        Self {
            id: m.volume_backup_id,
            name: m.name,
            volume_name: m.volume_name,
            prefix: m.prefix,
            service_type: format!("{:?}", m.service_type).to_lowercase(),
            app_name: m.app_name,
            cron_expression: m.cron_expression,
            turn_off: m.turn_off,
            enabled: m.enabled,
            application_id: m.application_id,
            destination_id: m.destination_id,
            replica_destination_id: m.replica_destination_id,
            last_success_at,
            created_at: m.created_at,
        }
    }
}

/// Scoping query for the volume-backups list (J-17, run 6).
///
/// `application_id` and `compose_id` scope the list to one parent service,
/// mirroring the domains list pattern; without filters the behavior is
/// unchanged.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListVolumeBackupsQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Scope to one compose service.
    pub compose_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListVolumeBackupsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List volume backups, optionally scoped by application/compose.
async fn volume_backup_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::volume_backup::Model, ApiError> {
    let label = format!("volume backup {id}");
    let row = oxploy_infra::db::services::infra::find_volume_backup_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("{label} not found")))?;
    super::ownership::volume_backup_owner(&row).require(auth, db, action, &label).await?;
    Ok(row)
}

async fn require_service(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    service_id: Option<&str>,
    app_name: &str,
) -> Result<(), ApiError> {
    let Some(id) = service_id.filter(|id| !id.is_empty()) else {
        return if super::ownership::instance_wide(auth) {
            Ok(())
        } else {
            Err(ApiError::BadRequest("application_id is required".to_owned()))
        };
    };
    super::ownership::any_service(auth, db, id, Action::Create).await?;
    let own_name = match oxploy_infra::db::services::core::find_application_by_id(db, id).await? {
        Some(app) => Some(app.app_name),
        None => oxploy_infra::db::services::core::find_compose_by_id(db, id)
            .await?
            .map(|compose| compose.app_name),
    };
    if own_name.is_some_and(|own| own != app_name) {
        return Err(ApiError::BadRequest("app_name is the app_name of the service".to_owned()));
    }
    Ok(())
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/volume-backups",
    operation_id = "volume_backups_list_volume_backups",
    tag = "volume_backups",
    params(ListVolumeBackupsQuery),
    responses((status = OK, body = PaginatedResponse<VolumeBackupResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_volume_backups(
    auth: AuthUser,
    Query(query): Query<ListVolumeBackupsQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<VolumeBackupResponse>>, ApiError> {
    use oxploy_infra::db::entities::volume_backup;
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let params = query.pagination();
    if let Some(id) = query.application_id.as_deref().or(query.compose_id.as_deref()) {
        super::ownership::any_service(&auth, &state.db, id, Action::Read).await?;
    }
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let rows = if let Some(app_id) = query.application_id {
        volume_backup::Entity::find()
            .filter(volume_backup::Column::ApplicationId.eq(app_id))
            .all(&state.db)
            .await?
    } else if let Some(compose_id) = query.compose_id {
        volume_backup::Entity::find()
            .filter(volume_backup::Column::ComposeId.eq(compose_id))
            .all(&state.db)
            .await?
    } else if !visible.unrestricted() {
        volume_backup::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| super::ownership::volume_backup_owner(row).visible(&auth, &visible))
            .collect()
    } else {
        oxploy_infra::db::services::infra::paginate::<volume_backup::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let total = rows.len();
    let items: Vec<VolumeBackupResponse> =
        rows.into_iter().map(VolumeBackupResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a volume backup.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
    #[garde(length(max = 255))]
    pub destination_id: String,
    #[garde(skip)]
    pub application_id: Option<String>,
    /// Optional second S3 destination that receives a copy after the primary upload (BAK-013).
    #[garde(skip)]
    pub replica_destination_id: Option<String>,
}

/// The service type a request names, as the row keeps it. A name that is no
/// service type of the list reads as `application`, as it always has.
fn service_type_of(name: &str) -> ServiceType {
    match name {
        "postgres" => ServiceType::Postgres,
        "mysql" => ServiceType::Mysql,
        "mariadb" => ServiceType::Mariadb,
        "mongo" => ServiceType::Mongo,
        "redis" => ServiceType::Redis,
        "compose" => ServiceType::Compose,
        _ => ServiceType::Application,
    }
}

/// Create a new volume backup.
///
/// POST /api/v1/volume-backups
///
/// The row is made enabled, and its cron is registered with the scheduler at
/// once (P08.S08): a cron the scheduler cannot read is refused here, as it is
/// on an update, instead of being kept as one that would never fire.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/volume-backups",
    operation_id = "volume_backups_create_volume_backup",
    tag = "volume_backups",
    request_body = CreateVolumeBackupRequest,
    responses((status = OK, body = VolumeBackupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateVolumeBackupRequest>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::VolumeBackup)?;
    body.validate()?;
    let service_type = service_type_of(&body.service_type);
    if let Err(msg) = oxploy_jobs::scheduler::validate_cron_expression(&body.cron_expression) {
        return Err(ApiError::BadRequest(msg));
    }
    require_service(&auth, &state.db, body.application_id.as_deref(), &body.app_name).await?;
    super::ownership::destination(&auth, &state.db, &body.destination_id).await?;
    let replica_destination_id =
        match body.replica_destination_id.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(replica_id) => {
                if replica_id == body.destination_id {
                    return Err(ApiError::BadRequest(
                        "replica_destination_id must differ from destination_id".to_owned(),
                    ));
                }
                super::ownership::destination(&auth, &state.db, replica_id).await?;
                Some(replica_id.to_owned())
            }
            None => None,
        };

    let created = oxploy_infra::db::services::infra::create_volume_backup(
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
    let item = match replica_destination_id {
        Some(replica_id) => {
            let mut active: volume_backup::ActiveModel = created.into();
            active.replica_destination_id = Set(Some(replica_id));
            active.update(&state.db).await?
        }
        None => created,
    };
    notify_scheduler_of_upsert(&state, &item).await;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Get a volume backup by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/volume-backups/{id}",
    operation_id = "volume_backups_get_volume_backup",
    tag = "volume_backups",
    params(("id" = String, Path)),
    responses((status = OK, body = VolumeBackupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let item = volume_backup_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Request body for updating a volume backup. A field left out keeps its
/// value.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateVolumeBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    /// The Docker volume to archive.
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
    /// Stop what uses the volume while it is copied, and start it again after.
    #[garde(skip)]
    pub turn_off: Option<bool>,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub destination_id: Option<String>,
    /// Optional second S3 destination that receives a copy after the primary
    /// upload (BAK-013). Pass an empty string to remove the replica.
    #[garde(skip)]
    pub replica_destination_id: Option<String>,
    /// How many archives of the volume to keep; 0 keeps them all.
    #[garde(range(min = 0))]
    pub keep_latest_count: Option<i32>,
}

/// Update a volume backup.
///
/// PATCH /api/v1/volume-backups/{id}
///
/// The destination it names after the change has to exist, and a cron
/// expression has to be one the scheduler reads, as for a database backup
/// ([`super::backup::update_backup`]). The scheduler is told of the row, so
/// its cron follows the change at once (P08.S08).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/volume-backups/{id}",
    operation_id = "volume_backups_update_volume_backup",
    tag = "volume_backups",
    params(("id" = String, Path)),
    request_body = UpdateVolumeBackupRequest,
    responses((status = OK, body = VolumeBackupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateVolumeBackupRequest>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::VolumeBackup)?;
    body.validate()?;
    let existing = volume_backup_for(&auth, &state.db, &id, Action::Update).await?;

    if let Some(app_name) = body.app_name.as_deref() {
        let service = existing.application_id.as_deref().or(existing.compose_id.as_deref());
        require_service(&auth, &state.db, service, app_name).await?;
    }

    let effective_primary = body
        .destination_id
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(existing.destination_id.as_str())
        .to_owned();
    if let Some(dest_id) = body.destination_id.as_deref().filter(|d| !d.is_empty()) {
        super::ownership::destination(&auth, &state.db, dest_id).await?;
    }
    let updated_replica = if let Some(raw) = body.replica_destination_id.as_deref() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Some(None)
        } else {
            if trimmed == effective_primary {
                return Err(ApiError::BadRequest(
                    "replica_destination_id must differ from destination_id".to_owned(),
                ));
            }
            super::ownership::destination(&auth, &state.db, trimmed).await?;
            Some(Some(trimmed.to_owned()))
        }
    } else {
        if existing.replica_destination_id.as_deref() == Some(effective_primary.as_str()) {
            return Err(ApiError::BadRequest(
                "destination_id cannot match the configured replica_destination_id".to_owned(),
            ));
        }
        None
    };
    if let Some(cron) = body.cron_expression.as_deref().filter(|c| !c.trim().is_empty())
        && let Err(msg) = oxploy_jobs::scheduler::validate_cron_expression(cron)
    {
        return Err(ApiError::BadRequest(msg));
    }

    let reset_missing_alert = body.cron_expression.is_some() || body.enabled.is_some();
    let mut active: oxploy_infra::db::entities::volume_backup::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(volume_name) = body.volume_name {
        check_volume_name(&volume_name)?;
        active.volume_name = Set(volume_name);
    }
    if let Some(prefix) = body.prefix {
        active.prefix = Set(prefix);
    }
    if let Some(service_type) = body.service_type {
        active.service_type = Set(service_type_of(&service_type));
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
    if reset_missing_alert {
        active.missing_alert_sent_at = Set(None);
    }
    if let Some(destination_id) = body.destination_id {
        active.destination_id = Set(destination_id);
    }
    if let Some(replica_opt) = updated_replica {
        active.replica_destination_id = Set(replica_opt);
    }
    if let Some(keep) = body.keep_latest_count {
        active.keep_latest_count = Set(Some(keep));
    }
    let updated = active.update(&state.db).await?;
    notify_scheduler_of_upsert(&state, &updated).await;
    Ok(Json(VolumeBackupResponse::from(updated)))
}

/// Tell the scheduler a volume backup row was created or changed, so that its
/// cron follows the row. A scheduler that cannot be told is logged: its next
/// sweep registers the cron from the database.
async fn notify_scheduler_of_upsert(state: &AppState, record: &volume_backup::Model) {
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.upsert_volume_backup_cron(record).await
    {
        tracing::warn!(
            volume_backup_id = %record.volume_backup_id,
            error = %e,
            "failed to notify scheduler of volume backup upsert"
        );
    }
}

/// What `POST /api/v1/volume-backups/{id}/run` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RunVolumeBackupResponse {
    pub ok: bool,
    pub message: String,
    pub volume_backup_id: String,
    /// The job that runs the backup.
    pub job_id: String,
    /// The deployment whose log the job writes while it runs.
    pub deployment_id: String,
    /// That log, under the data directory.
    pub log_path: String,
    /// The WebSocket that streams that log: the one deployments use.
    pub log_stream: String,
}

/// Run a volume backup now.
///
/// POST /api/v1/volume-backups/{id}/run
///
/// Puts on the queue the job that archives the volume on the server of the
/// application or compose the backup was made for, and uploads it to the
/// destination. When the backup says so, what uses the volume is stopped
/// while it is copied and started again after, however the copy went. The job
/// writes the log of its deployment while it runs, which `log_stream` sends
/// as it is written, as a deploy's log is.
///
/// The cron of the volume backup and the catch-up of a missed run put the same
/// job on the queue through the same function
/// ([`oxploy_jobs::backup::queue_volume_backup`], P08.S08).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/volume-backups/{id}/run",
    operation_id = "volume_backups_run_volume_backup_manually",
    tag = "volume_backups",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = RunVolumeBackupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_volume_backup_manually(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunVolumeBackupResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::VolumeBackup)?;
    let backup = volume_backup_for(&auth, &state.db, &id, Action::Execute).await?;
    check_volume_name(&backup.volume_name)?;
    let queued = oxploy_jobs::backup::queue_volume_backup(
        &state.db,
        &state.config.data_dir,
        &backup,
        crate::routers::actor_of(&auth),
    )
    .await
    .map_err(job_error)?;

    let log_stream = format!("/ws/listen-deployment/{}", queued.deployment_id);
    let message = "volume backup job queued: its log is written while it runs, and log_stream sends each line as it is written".to_owned();
    Ok((
        StatusCode::ACCEPTED,
        Json(RunVolumeBackupResponse {
            ok: true,
            message,
            volume_backup_id: backup.volume_backup_id,
            job_id: queued.job_id,
            deployment_id: queued.deployment_id,
            log_path: queued.log_path,
            log_stream,
        }),
    ))
}

/// Request body for restoring a volume backup with logs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RestoreVolumeBackupWithLogsRequest {
    /// The file to restore: the key of an archive of this volume in its
    /// destination. If empty, the newest one is restored.
    pub backup_file: Option<String>,
}

/// What `POST /api/v1/volume-backups/{id}/restore-with-logs` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RestoreVolumeBackupWithLogsResponse {
    pub ok: bool,
    pub message: String,
    pub volume_backup_id: String,
    /// The file the restore reads.
    pub s3_key: String,
    /// The job that runs the restore.
    pub job_id: String,
    /// The deployment whose log the restore writes while it runs.
    pub deployment_id: String,
    /// That log, under the data directory.
    pub log_path: String,
    /// The WebSocket that streams that log: the one deployments use.
    pub log_stream: String,
}

/// Restore the volume of a volume backup, with a live log.
///
/// POST /api/v1/volume-backups/{id}/restore-with-logs
///
/// Puts on the queue the job that downloads the archive and extracts it into
/// the volume on the server the backup was made for. Nothing that uses the
/// volume may exist on that server, stopped or running: the job refuses, and
/// its log says what is in the way. The job and the deployment whose log it
/// writes are written in one transaction, as a database restore's are
/// ([`super::backup::queue_restore`]).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/volume-backups/{id}/restore-with-logs",
    operation_id = "volume_backups_restore_volume_backup_with_logs",
    tag = "volume_backups",
    params(("id" = String, Path)),
    request_body = RestoreVolumeBackupWithLogsRequest,
    responses((status = ACCEPTED, body = RestoreVolumeBackupWithLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn restore_volume_backup_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RestoreVolumeBackupWithLogsRequest>,
) -> Result<(StatusCode, Json<RestoreVolumeBackupWithLogsResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::VolumeBackup)?;
    let backup = volume_backup_for(&auth, &state.db, &id, Action::Execute).await?;
    check_volume_name(&backup.volume_name)?;
    let server_id =
        oxploy_jobs::backup::volume_backup_server(&state.db, &backup).await.map_err(job_error)?;
    let s3_key = match body.backup_file.filter(|key| !key.is_empty()) {
        Some(key) => {
            let folder = oxploy_jobs::backup::volume_archive_folder(
                &backup.app_name,
                &backup.prefix,
                &backup.volume_name,
            );
            if !key.starts_with(&folder)
                || key.ends_with('/')
                || key.split('/').any(|part| part == "..")
            {
                return Err(ApiError::BadRequest(format!(
                    "backup_file must name an archive of this volume, under {folder}"
                )));
            }
            key
        }
        None => newest_archive(&state, &backup).await?,
    };

    let log_path =
        format!("{}/logs/restores/{}.log", state.config.data_dir, backup.volume_backup_id);
    let tx = state.db.begin().await?;
    let deployment = oxploy_infra::db::services::core::create_volume_backup_deployment(
        &tx,
        format!("Volume restore: {}", backup.volume_name),
        log_path.clone(),
        backup.volume_backup_id.clone(),
    )
    .await?;
    let job = oxploy_jobs::job::VolumeRestoreJob {
        backup_id: backup.volume_backup_id.clone(),
        destination_id: backup.destination_id.clone(),
        app_name: backup.app_name.clone(),
        prefix: backup.prefix.clone(),
        s3_key: s3_key.clone(),
        volume_name: backup.volume_name.clone(),
        server_id: server_id.clone(),
        log_path: Some(log_path.clone()),
        deployment_id: Some(deployment.deployment_id.clone()),
        data_dir: Some(state.config.data_dir.clone()),
    };
    let new_job = oxploy_jobs::queue::NewJob::new(
        JobKind::VolumeRestore,
        &job,
        job.server_id.as_deref(),
        crate::routers::actor_of(&auth),
    )
    .map_err(ApiError::from)?;
    let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    let log_stream = format!("/ws/listen-deployment/{}", deployment.deployment_id);
    let message = "volume restore job queued: its log is written while it runs, and log_stream sends each line as it is written".to_owned();
    Ok((
        StatusCode::ACCEPTED,
        Json(RestoreVolumeBackupWithLogsResponse {
            ok: true,
            message,
            volume_backup_id: backup.volume_backup_id,
            s3_key,
            job_id: queued.id,
            deployment_id: deployment.deployment_id,
            log_stream,
            log_path,
        }),
    ))
}

/// Refuse a volume name that is not a Docker volume name: the archive and
/// the restore mount the volume by that name.
fn check_volume_name(name: &str) -> Result<(), ApiError> {
    if !oxploy_jobs::backup::is_valid_docker_volume_name(name) {
        return Err(ApiError::BadRequest(format!(
            "invalid volume name '{name}': must start alphanumeric and contain only letters, digits, '_', '.' or '-'"
        )));
    }
    Ok(())
}

/// What the API answers for an error of the code the routes of a volume backup
/// share with its job: a service the backup was made for that is gone is 404.
fn job_error(error: oxploy_jobs::JobError) -> ApiError {
    match error {
        oxploy_jobs::JobError::NotFound { resource_type, id } => {
            ApiError::NotFound(format!("{resource_type} {id} not found"))
        }
        other => ApiError::Internal(other.to_string()),
    }
}

/// The client of the destination of `backup`.
async fn s3_of(
    state: &AppState,
    backup: &oxploy_infra::db::entities::volume_backup::Model,
) -> Result<ObjectStore, ApiError> {
    if backup.destination_id.is_empty() {
        return Ok(ObjectStore::Local(LocalStore::new(
            std::path::PathBuf::from(&state.config.data_dir).join("local-backups"),
        )));
    }
    let destination = oxploy_infra::db::services::infra::find_destination_by_id(
        &state.db,
        &backup.destination_id,
    )
    .await?
    .ok_or_else(|| {
        ApiError::NotFound(format!("destination {} not found", backup.destination_id))
    })?;
    let key = state.encryption_key.as_deref();
    let access_key = crate::crypto::decrypt_value(key, &destination.access_key).map_err(|e| {
        ApiError::Internal(format!("failed to decrypt destination access key: {e}"))
    })?;
    let secret_key =
        crate::crypto::decrypt_value(key, &destination.secret_access_key).map_err(|e| {
            ApiError::Internal(format!("failed to decrypt destination secret key: {e}"))
        })?;
    Ok(ObjectStore::S3(
        S3Service::for_destination(&destination, &access_key, &secret_key)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to create S3 client: {e}")))?,
    ))
}

/// The newest archive of the volume of `backup` in its destination, as the
/// job of a restore reads when the request names no file. Every page of the
/// listing is read, as it is for a database, a compose and a web-server backup
/// (P08.S10).
async fn newest_archive(
    state: &AppState,
    backup: &oxploy_infra::db::entities::volume_backup::Model,
) -> Result<String, ApiError> {
    let s3 = s3_of(state, backup).await?;
    let folder = oxploy_jobs::backup::volume_archive_folder(
        &backup.app_name,
        &backup.prefix,
        &backup.volume_name,
    );
    match oxploy_jobs::backup::newest_volume_archive(
        &s3,
        &backup.app_name,
        &backup.prefix,
        &backup.volume_name,
    )
    .await
    {
        Ok(newest) => Ok(newest),
        Err(oxploy_jobs::JobError::NotFound { .. }) => Err(ApiError::NotFound(format!(
            "no archive of the volume {} under {folder}",
            backup.volume_name
        ))),
        Err(error @ oxploy_jobs::JobError::S3(_)) => Err(ApiError::Upstream(format!(
            "failed to list the archives of the volume under {folder}: {error}"
        ))),
        Err(other) => Err(job_error(other)),
    }
}

/// Delete a volume backup by ID.
///
/// DELETE /api/v1/volume-backups/{id}
///
/// Its cron is removed from the scheduler with the row (P08.S08).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/volume-backups/{id}",
    operation_id = "volume_backups_delete_volume_backup",
    tag = "volume_backups",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::VolumeBackup)?;
    volume_backup_for(&auth, &state.db, &id, Action::Delete).await?;
    let res = oxploy_infra::db::services::infra::delete_volume_backup(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("volume backup {id} not found")));
    }
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.remove_volume_backup_cron(&id).await
    {
        tracing::warn!(volume_backup_id = %id, error = %e, "failed to notify scheduler of volume backup delete");
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Which page of the runs of a volume backup to answer.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ListVolumeBackupExecutionsQuery {
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

/// One run of a volume backup.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct VolumeBackupExecutionResponse {
    /// The job that ran the backup.
    pub job_id: String,
    pub volume_backup_id: String,
    /// The deployment whose log the run wrote.
    pub deployment_id: Option<String>,
    /// The state of the job.
    pub status: String,
    /// How many bytes the run uploaded, once its upload ended.
    pub size_bytes: Option<i64>,
    /// How long workers ran the job in total.
    pub duration_ms: i64,
    /// The key of the file the run uploaded.
    pub file_key: Option<String>,
    /// Why the run failed, or why it was cancelled.
    pub error: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

impl From<volume_backup_execution::Model> for VolumeBackupExecutionResponse {
    fn from(m: volume_backup_execution::Model) -> Self {
        let stamp = |at: time::OffsetDateTime| {
            at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
        };
        Self {
            job_id: m.job_id,
            volume_backup_id: m.volume_backup_id,
            deployment_id: m.deployment_id,
            status: m.status.to_string(),
            size_bytes: m.size_bytes,
            duration_ms: m.duration_ms,
            file_key: m.file_key,
            error: m.error,
            created_at: stamp(m.created_at),
            started_at: m.started_at.map(stamp),
            finished_at: m.finished_at.map(stamp),
        }
    }
}

/// The runs of one volume backup, newest first.
#[instrument(skip(auth, state))]
#[utoipa::path(
    get,
    path = "/volume-backups/{id}/executions",
    operation_id = "volume_backups_list_executions",
    tag = "volume_backups",
    params(("id" = String, Path), ListVolumeBackupExecutionsQuery),
    responses((status = OK, body = PaginatedResponse<VolumeBackupExecutionResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_volume_backup_executions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListVolumeBackupExecutionsQuery>,
) -> Result<Json<PaginatedResponse<VolumeBackupExecutionResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    volume_backup_for(&auth, &state.db, &id, Action::Read).await?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let runs = volume_backup_execution::Entity::find()
        .filter(volume_backup_execution::Column::VolumeBackupId.eq(id))
        .order_by_desc(volume_backup_execution::Column::CreatedAt)
        .order_by_desc(volume_backup_execution::Column::JobId)
        .paginate(&state.db, params.limit());
    let total = runs.num_items().await?;
    let rows = runs.fetch_page(params.page.saturating_sub(1) as u64).await?;
    let items = rows.into_iter().map(VolumeBackupExecutionResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, usize::try_from(total).unwrap_or(usize::MAX))))
}

#[cfg(test)]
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
            replica_destination_id: None,
            last_success_at: None,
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
            replica_destination_id: None,
            last_success_at: None,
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
            replica_destination_id: None,
            last_success_at: None,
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
            replica_destination_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_name() {
        let req = CreateVolumeBackupRequest {
            name: String::new(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_volume_name() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: String::new(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_prefix() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: String::new(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_service_type() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: String::new(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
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
            app_name: String::new(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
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
            cron_expression: String::new(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
            replica_destination_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_destination_id_is_local() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: String::new(),
            application_id: None,
            replica_destination_id: None,
        };
        // An empty destination is a local-only volume backup (BAK-016).
        assert!(req.validate().is_ok());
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
            replica_destination_id: None,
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
            replica_destination_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_extra_fields_rejected() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","destination_id":"d","unexpected":123
        }"#;
        assert!(serde_json::from_str::<CreateVolumeBackupRequest>(raw).is_err());
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_missing_required_rejects() {
        let raw = r#"{"name":"b"}"#;
        let result: Result<CreateVolumeBackupRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
